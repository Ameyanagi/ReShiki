use super::*;
use iced::advanced::{
    Layout, Shell, clipboard, layout, mouse,
    renderer::Headless,
    widget::{Tree, operation},
};
use iced::{Event, Rectangle, Size};

fn app(busy: bool) -> App {
    let (mut app, _) = App::new();
    app.recovered.clear();
    app.inspector_open = true;
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.tab.saved = app.tab.doc.clone();
    app.tab.busy = busy;
    app
}

#[tokio::test]
#[ignore = "Opt-in renderer layout and pointer checks"]
async fn cleanup_split_button_fits_and_clicks_in_default_workspaces() {
    use super::super::cleanup::Action;
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    for size in [crate::MIN_DESKTOP_SIZE, Size::new(1280., 820.)] {
        for busy in [false, true] {
            for id in ["header-cleanup", "header-cleanup-options"] {
                let mut app = app(busy);
                let mut view = app.view();
                let mut tree = Tree::new(view.as_widget());
                let node = view.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &layout::Limits::new(Size::ZERO, size),
                );
                let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
                view.as_widget_mut().operate(
                    &mut tree,
                    Layout::new(&node),
                    &renderer,
                    &mut operation::black_box(&mut collect),
                );
                let controls = &collect.snapshot().nodes;
                let control = controls.iter().find(|n| n.id == id).unwrap();
                let visible = control.visible_bounds.expect("visible Clean up control");
                assert!(
                    (visible.width - control.bounds.width).abs() < 0.1
                        && (visible.height - control.bounds.height).abs() < 0.1,
                    "Clipped {id} at {size:?}: {control:?}"
                );
                let cursor = mouse::Cursor::Available(control.bounds.center());
                let mut messages = vec![];
                for event in [mouse::Event::ButtonPressed, mouse::Event::ButtonReleased] {
                    view.as_widget_mut().update(
                        &mut tree,
                        &Event::Mouse(event(mouse::Button::Left)),
                        Layout::new(&node),
                        cursor,
                        &renderer,
                        &mut clipboard::Null,
                        &mut Shell::new(&mut messages),
                        &Rectangle::with_size(size),
                    );
                }
                drop(view);
                let actions: Vec<_> = messages
                    .into_iter()
                    .filter(|message| matches!(message, Message::Cleanup(_)))
                    .collect();
                if id == "header-cleanup" {
                    if busy {
                        assert!(actions.is_empty(), "Clean up waits for the running job");
                    } else {
                        assert!(matches!(
                            actions.as_slice(),
                            [Message::Cleanup(Action::Begin)]
                        ));
                    }
                    continue;
                }
                // The options stay available while a cleanup runs.
                assert!(matches!(
                    actions.as_slice(),
                    [Message::Cleanup(Action::Menu(true))]
                ));
                for message in actions {
                    let _ = app.update(message);
                }
                assert!(app.cleanup_menu);
            }
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer cleanup menu activation and contextual enablement"]
async fn cleanup_cycle_menu_item_is_contextual_and_applies_immediately() {
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Activate, Collect};
    use reshiki::document::{Document, Point};

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    for size in [crate::MIN_DESKTOP_SIZE, Size::new(1280., 820.)] {
        for context in ["none", "molecule", "empty cycle", "part", "cycle", "busy"] {
            let mut app = app(false);
            app.viewport = size;
            app.tab.doc = Document::default();
            let parts = [
                app.tab.doc.add_atom("C", Point::new(0., -200.)),
                app.tab.doc.add_atom("O", Point::new(170., 90.)),
                app.tab.doc.add_atom("N", Point::new(-230., 90.)),
            ];
            let (id, _) = reshiki::cycles::make(&mut app.tab.doc, &parts).unwrap();
            app.tab.doc.translate(&[parts[1]], -50., 20.);
            app.tab.selected = match context {
                "none" => vec![],
                "molecule" => vec![app.tab.doc.add_atom("F", Point::new(1000., 0.))],
                "empty cycle" => vec![reshiki::cycles::insert(
                    &mut app.tab.doc,
                    Point::new(1000., 0.),
                    100.,
                )],
                "part" => vec![parts[0]],
                _ => vec![id],
            };
            app.tab.busy = context == "busy";
            app.cleanup_menu = true;
            let before = app.tab.doc.clone();
            let frames = app.tab.history.undo_frames().len();
            let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
            let mut collect = Collect::new(Rectangle::with_size(size));
            ui.operate(&renderer, &mut operation::black_box(&mut collect));
            let snapshot = collect.snapshot();
            assert!(snapshot.duplicate_ids.is_empty());
            let item = snapshot
                .nodes
                .iter()
                .find(|n| n.id == "cleanup-cycle")
                .unwrap();
            assert_eq!(item.name, "Clean up cycle");
            assert_eq!(item.enabled, context == "cycle", "{context}");
            let visible = item.visible_bounds.expect("cycle cleanup stays visible");
            assert!((visible.height - item.bounds.height).abs() < 0.1);
            let mut activate = Activate::<Message>::new("cleanup-cycle");
            ui.operate(&renderer, &mut operation::black_box(&mut activate));
            let message = activate.message().cloned();
            drop(ui);
            if context != "cycle" {
                assert!(message.is_none(), "{context}");
                continue;
            }
            let message = message.expect("selected cycle offers cleanup");
            assert!(matches!(
                message,
                Message::Cycle(super::super::cycles::Action::Tidy)
            ));
            let _ = app.update(message);
            assert!(!app.cleanup_menu);
            assert!(!app.error, "{}", app.status);
            assert_ne!(app.tab.doc, before);
            assert!(app.tab.cycle_inputs.proposal.is_none());
            assert_eq!(app.tab.history.undo_frames().len(), frames + 1);
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer cleanup layout choice"]
async fn cleanup_layout_choice_is_named_checked_and_scrolls_on_short_windows() {
    use super::super::cleanup::Action;
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Activate, Collect};
    use reshiki::cleanup::Layout;

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    // A window shorter than the menu scrolls it rather than clip its rows.
    for size in [
        crate::MIN_DESKTOP_SIZE,
        Size::new(1024., 360.),
        Size::new(1280., 820.),
    ] {
        for chosen in [Layout::Automatic, Layout::Native, Layout::CoordGen] {
            let mut app = app(false);
            app.viewport = size;
            app.cleanup_options.layout = chosen;
            let drawing = app.tab.doc.clone();
            // The open menu's overlay takes the operations, so the main
            // button is read from the toolbar while the menu is closed.
            let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
            let mut collect = Collect::new(Rectangle::with_size(size));
            ui.operate(&renderer, &mut operation::black_box(&mut collect));
            let toolbar = collect.snapshot();
            drop(ui);
            let main = toolbar.nodes.iter().find(|n| n.id == "header-cleanup");
            let main = main.unwrap_or_else(|| {
                let ids: Vec<_> = toolbar.nodes.iter().map(|n| &n.id).collect();
                panic!("No header-cleanup at {size:?} among {ids:?}")
            });
            // The main button names a forced engine and its shortcut, in the
            // platform's notation.
            let title = match chosen {
                Layout::Automatic => "Clean up",
                Layout::Native => "Clean up (Native)",
                Layout::CoordGen => "Clean up (CoordGen)",
            };
            let keys = super::super::shortcuts::keys(
                iced::keyboard::Modifiers::COMMAND | iced::keyboard::Modifiers::SHIFT,
                "K",
            );
            assert_eq!(
                main.name,
                format!("{title} · {keys}"),
                "{chosen:?} at {size:?}: {main:?}"
            );

            app.cleanup_menu = true;
            let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
            let mut collect = Collect::new(Rectangle::with_size(size));
            ui.operate(&renderer, &mut operation::black_box(&mut collect));
            let snapshot = collect.snapshot();
            assert!(
                snapshot.duplicate_ids.is_empty(),
                "{:?}",
                snapshot.duplicate_ids
            );
            // Exactly one engine is checked.
            for (id, name, layout) in [
                ("cleanup-layout-auto", "Automatic", Layout::Automatic),
                ("cleanup-layout-native", "Native", Layout::Native),
                ("cleanup-layout-coordgen", "CoordGen", Layout::CoordGen),
            ] {
                let node = snapshot.nodes.iter().find(|n| n.id == id);
                let node = node.unwrap_or_else(|| {
                    let ids: Vec<_> = snapshot.nodes.iter().map(|n| &n.id).collect();
                    panic!("No {id} at {size:?} among {ids:?}")
                });
                assert_eq!(node.name, name, "{id} at {size:?}");
                assert_eq!(node.checked, Some(layout == chosen), "{id} at {size:?}");
                let visible = node.visible_bounds.expect("layout choice stays visible");
                assert!(
                    (visible.width - node.bounds.width).abs() < 0.1
                        && (visible.height - node.bounds.height).abs() < 0.1,
                    "Clipped {id} at {size:?}: {node:?}"
                );
            }
            // Rows below the window's edge are scrolled out, never cut off
            // by it: every menu row lies inside the window.
            for node in snapshot
                .nodes
                .iter()
                .filter(|n| n.id.starts_with("cleanup-"))
            {
                if let Some(visible) = node.visible_bounds {
                    assert!(
                        visible.y + visible.height <= size.height + 0.1,
                        "{size:?}: {node:?}"
                    );
                }
            }
            if size.height >= crate::MIN_DESKTOP_SIZE.height {
                let cycle = snapshot
                    .nodes
                    .iter()
                    .find(|n| n.id == "cleanup-cycle")
                    .expect("Clean up cycle row");
                let visible = cycle.visible_bounds.expect("last row fits");
                assert!(
                    (visible.height - cycle.bounds.height).abs() < 0.1,
                    "{size:?}: {cycle:?}"
                );
            }
            // Each row picks its engine; the next pass rebuilds the view.
            let (id, next) = match chosen {
                Layout::Automatic => ("cleanup-layout-native", Layout::Native),
                Layout::Native => ("cleanup-layout-coordgen", Layout::CoordGen),
                Layout::CoordGen => ("cleanup-layout-auto", Layout::Automatic),
            };
            let mut activate = Activate::<Message>::new(id);
            ui.operate(&renderer, &mut operation::black_box(&mut activate));
            let message = activate
                .message()
                .cloned()
                .expect("every engine is enabled");
            drop(ui);
            assert!(
                matches!(message, Message::Cleanup(Action::Layout(l)) if l == next),
                "{id} sent {message:?}"
            );
            let _ = app.update(message);
            assert_eq!(app.cleanup_options.layout, next);
            assert!(!app.tab.busy);
            assert_eq!(app.tab.doc, drawing, "Choosing a layout redraws nothing");
        }
    }
}
