use super::*;

struct CanvasBounds(Option<Rectangle>);
impl Operation for CanvasBounds {
    fn traverse(&mut self, children: &mut dyn FnMut(&mut dyn Operation)) {
        children(self);
    }
    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&Id::new("atom-text-canvas")) {
            self.0 = Some(bounds);
        }
    }
}

struct CanvasText {
    bounds: Rectangle,
    labels: Vec<String>,
}
impl Operation for CanvasText {
    fn traverse(&mut self, children: &mut dyn FnMut(&mut dyn Operation)) {
        children(self);
    }
    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        if bounds.intersection(&self.bounds).is_some() && !text.is_empty() {
            self.labels.push(text.into());
        }
    }
}

fn clear_canvas(ui: &mut Ui, app: &mut App) -> Rectangle {
    assert!(app.tab.doc.object_ids().next().is_none());
    let mut canvas = CanvasBounds(None);
    ui.inspect(app, &mut canvas);
    let bounds = canvas.0.expect("actual drawing bounds");
    app.viewport = bounds.size();
    let inside = bounds.shrink(2.);
    let snapshot = ui.semantics(app);
    assert!(snapshot.duplicate_ids.is_empty());
    assert!(
        snapshot.nodes.iter().all(|node| node
            .visible_bounds
            .is_none_or(|node| node.intersection(&inside).is_none())),
        "An empty canvas has no startup controls: {:?}",
        snapshot.nodes
    );
    let mut text = CanvasText {
        bounds: inside,
        labels: vec![],
    };
    ui.inspect(app, &mut text);
    assert!(text.labels.is_empty(), "{:?}", text.labels);
    assert!(!app.tab.dirty());
    bounds
}

#[tokio::test]
#[ignore = "Opt-in actual blank canvas, drawing input, tab lifecycle and drag feedback"]
async fn empty_canvas_keeps_drawing_tabs_and_drop_feedback_without_startup_widgets() {
    let mut ui = Ui::new().await;
    for size in [Size::new(900., 640.), Size::new(700., 680.)] {
        ui.viewport = Rectangle::with_size(size);
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.fit_to_view = false;
        app.inspector_open = false;
        let drawing = app.tab.doc.clone();
        let original = app.tab.id;
        clear_canvas(&mut ui, &mut app);
        assert!(!app.tab.history.can_undo());
        assert!(
            ui.semantics(&app)
                .nodes
                .iter()
                .any(|node| node.id == "header-open" && node.enabled)
        );

        ui.key(
            &mut app,
            Key::Character("n".into()),
            Code::KeyN,
            Modifiers::empty(),
            Some("n"),
        )
        .await;
        assert_eq!(app.tab.doc.atoms.len(), 1, "Typing reaches the drawing");
        assert_eq!(app.tab.doc.atoms[0].element, "N");
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, drawing);
        clear_canvas(&mut ui, &mut app);
        assert!(!app.tab.history.can_undo());

        let task = app.update(Message::New);
        ui.run_task(&mut app, task).await;
        clear_canvas(&mut ui, &mut app);
        assert_ne!(app.tab.id, original);
        app.add_tab();
        clear_canvas(&mut ui, &mut app);
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(original)));
        clear_canvas(&mut ui, &mut app);
        app.show_opened(reshiki::document::Document::default(), None);
        let bounds = clear_canvas(&mut ui, &mut app);

        let revision = app.tab.revision;
        let _ = app.update(Message::Imports(crate::app::import::Action::Hovered(
            "sample.rsk".into(),
        )));
        let label = ui.text(&app, "Drop to open · sample.rsk");
        assert!(bounds.contains(label.center()));
        let _ = app.update(Message::Imports(crate::app::import::Action::Left));
        clear_canvas(&mut ui, &mut app);
        app.browser_drag(1);
        let label = ui.text(&app, "Drop to open");
        assert!(bounds.contains(label.center()));
        app.browser_drag(0);
        clear_canvas(&mut ui, &mut app);
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
    }
}

#[tokio::test]
async fn table_tool_takes_the_first_drag_after_arming_the_caption_fill_picker() {
    use crate::app::{color_pick::Field, typography::background::Action};
    use reshiki::document::{Annotation, Point};
    use reshiki::graphics::GraphicKind;

    let mut ui = Ui::with_backend(Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(ui.viewport.size()));
    app.tab.fit_to_view = false;
    app.tab.camera.zoom = 1.;
    app.tab.doc.annotations.push(Annotation {
        id: 1,
        position: Point::new(-150., -100.),
        text: "Caption".into(),
        format: Default::default(),
        angle: 0.,
        background: None,
    });
    app.set_selection(vec![1]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Pick(Field::Fill)));
    assert!(app.tab.color_pick.is_some());

    let table = Tool::Graphic(GraphicKind::Table);
    let button = ui.bounds(&app, &format!("tool-{table:?}")).center();
    ui.click(&mut app, button);
    assert_eq!(app.tool, table);
    let mut canvas = CanvasBounds(None);
    ui.inspect(&app, &mut canvas);
    let from = app.guides.paper(canvas.0.unwrap()).center();
    let to = from + iced::Vector::new(200., 120.);
    ui.drag(&mut app, from, to).await;
    assert_eq!(app.tab.doc.graphics.len(), 1, "{}", app.status);
    assert!(app.tab.doc.graphics[0].table.is_some());
    assert_eq!(app.tab.doc.annotations, before.annotations);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
async fn select_all_before_a_queued_atom_pick_cannot_recolor_both_captions() {
    use crate::app::{color_pick::Field, typography::background::Action};
    use crate::canvas::Edit;
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::{
        canvas_theme::ColorTheme,
        document::{Annotation, Point},
    };

    let mut ui = Ui::with_backend(Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.fit_to_view = false;
    let _ = app.update(Message::WindowSize(ui.viewport.size()));
    app.tab.doc.color_theme = ColorTheme::Jmol;
    let atom = app.tab.doc.add_atom("N", Point::default());
    for (id, x) in [(2, -160.), (3, 160.)] {
        app.tab.doc.annotations.push(Annotation {
            id,
            position: Point::new(x, 0.),
            text: format!("Label {id}"),
            format: Default::default(),
            angle: 0.,
            background: None,
        });
    }
    app.set_selection(vec![2]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::TextBackground(Action::Pick(Field::Stroke)));
    assert!(app.tab.color_pick.is_some());
    let mut bounds = CanvasBounds(None);
    ui.inspect(&app, &mut bounds);
    let paper = app.guides.paper(bounds.0.unwrap());
    let point =
        app.tab.camera.screen(Point::default(), paper) + iced::Vector::new(paper.x, paper.y);
    let mut tree = UserInterface::build(
        app.view(),
        ui.viewport.size(),
        Cache::new(),
        &mut ui.renderer,
    );
    let mut messages = Vec::new();
    let _ = tree.update(
        &[
            press(
                Key::Character("a".into()),
                Code::KeyA,
                Modifiers::COMMAND,
                None,
            ),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ],
        mouse::Cursor::Available(point),
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    drop(tree);
    let [
        Message::SelectAll,
        Message::CanvasInput(_, Edit::SampleColor(at, radius)),
    ] = messages.as_slice()
    else {
        panic!("expected Select All followed by an eyedropper click, got {messages:?}");
    };
    assert_eq!(
        crate::canvas::probe_at(&app.tab.doc, *at, *radius),
        crate::canvas::Probe::Atom(atom)
    );
    apply(&mut app, messages);
    assert_eq!(app.tab.selected, app.tab.doc.all_ids());
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    assert!(app.tab.color_pick.is_none());
}

fn send_mouse(ui: &mut Ui, app: &mut App, point: iced::Point, event: mouse::Event) {
    let (_, messages) = ui.event(app, Event::Mouse(event), mouse::Cursor::Available(point));
    apply(app, messages);
}

#[tokio::test]
#[ignore = "Opt-in drawing gestures across real tab shortcuts"]
async fn switching_drawings_during_a_bond_or_move_drops_the_old_gesture() {
    let mut ui = Ui::new().await;
    #[derive(Clone, Copy, Debug)]
    enum Drag {
        Bond,
        Atom,
        ModelFrame,
        Turn,
    }

    for (drag, batched) in [
        (Drag::Bond, false),
        (Drag::Atom, false),
        (Drag::Bond, true),
        (Drag::ModelFrame, false),
        (Drag::Turn, true),
    ] {
        let (mut app, _) = App::new();
        app.inspector_open = false;
        app.tool = if matches!(drag, Drag::Bond) {
            Tool::Bond(1)
        } else {
            Tool::Select
        };
        app.tab.busy = false;
        // Both drawings allocate the same IDs, so an unscoped move or
        // turn can find a real but unrelated target in the second drawing.
        let prepare = |app: &mut App, element| {
            app.tab.fit_to_view = false;
            app.tab.camera.zoom = 1.;
            match drag {
                Drag::Bond => {}
                Drag::Atom => {
                    app.tab.doc.add_atom(element, Default::default());
                }
                Drag::ModelFrame | Drag::Turn => {
                    app.tab.doc = reshiki::document::Document::from_native_file(include_bytes!(
                        "../../../tests/fixtures/models3d/model-frame-methanol.rsk"
                    ))
                    .unwrap();
                    app.tab.selected = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
                }
            }
        };
        prepare(&mut app, "O");
        let first = app.tab.id;
        let original = app.tab.doc.clone();
        app.add_tab();
        prepare(&mut app, "N");
        let second = app.tab.id;
        let before = app.tab.doc.clone();
        let revision = app.tab.revision;
        app.select_tab(0);

        let mut bounds = CanvasBounds(None);
        ui.inspect(&app, &mut bounds);
        let paper = app.guides.paper(bounds.0.unwrap());
        let start = if let Some(model) = original.models.first() {
            let (lo, hi) = reshiki::models3d::frame(&original, model).unwrap();
            let x = if matches!(drag, Drag::Turn) {
                (lo.x + hi.x) / 2.
            } else {
                lo.x - 8.
            };
            let p = reshiki::document::Point::new(x, (lo.y + hi.y) / 2.);
            app.tab.camera.screen(p, paper) + iced::Vector::new(paper.x, paper.y)
        } else {
            paper.center()
        };
        let end = start + iced::Vector::new(60., 0.);
        let begin = |ui: &mut Ui, app: &mut App| {
            for (p, event) in [
                (start, mouse::Event::CursorMoved { position: start }),
                (start, mouse::Event::ButtonPressed(mouse::Button::Left)),
                (end, mouse::Event::CursorMoved { position: end }),
            ] {
                send_mouse(ui, app, p, event);
            }
            assert!(app.canvas_pointer.held());
        };
        begin(&mut ui, &mut app);
        let release = mouse::Event::ButtonReleased(mouse::Button::Left);
        let switch = press(
            Key::Character("2".into()),
            Code::Digit2,
            Modifiers::COMMAND,
            Some("2"),
        );
        let cursor = mouse::Cursor::Available(end);
        let (_, mut messages) = ui.event(&app, switch, cursor);
        if batched {
            // The runtime can publish both messages before rebuilding the tree.
            messages.extend(ui.event(&app, Event::Mouse(release), cursor).1);
        }
        apply(&mut app, messages);
        assert_eq!(app.tab.id, second);
        if !batched {
            send_mouse(&mut ui, &mut app, end, release);
        }
        assert_eq!(app.tab.doc, before, "{drag:?} landed in the next drawing");
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
        let source = app.strip().find(|t| t.id == first).unwrap();
        assert_eq!(source.doc, original);
        assert!(!source.history.can_undo());

        begin(&mut ui, &mut app);
        send_mouse(&mut ui, &mut app, end, release);
        assert_ne!(app.tab.doc, before, "fresh {drag:?} was lost");
        match drag {
            Drag::Turn => assert_ne!(app.tab.doc.models[0].rotation, before.models[0].rotation),
            Drag::ModelFrame => {
                assert_ne!(app.tab.doc.atoms, before.atoms);
                assert_eq!(app.tab.doc.models[0].rotation, before.models[0].rotation);
            }
            _ => {}
        }
        assert_eq!(app.tab.history.undo_frames().len(), 1);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
}

#[tokio::test]
#[ignore = "Opt-in drawing gestures across file replacement and history shortcuts"]
async fn replacing_or_undoing_a_drawing_ends_the_held_gesture() {
    let mut ui = Ui::new().await;
    for replace in [false, true] {
        for batched in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.inspector_open = false;
            app.tab.fit_to_view = false;
            app.tool = if replace { Tool::Erase } else { Tool::Bond(1) };
            let mut bounds = CanvasBounds(None);
            ui.inspect(&app, &mut bounds);
            let middle = app.guides.paper(bounds.0.unwrap()).center();
            let end = middle + iced::Vector::new(64., 0.);
            let down = mouse::Event::ButtonPressed(mouse::Button::Left);
            let up = mouse::Event::ButtonReleased(mouse::Button::Left);
            if !replace {
                send_mouse(&mut ui, &mut app, middle, down);
                send_mouse(&mut ui, &mut app, middle, up);
                assert!(app.tab.history.can_undo());
            }
            let original = app.tab.doc.clone();
            let tab = app.tab.id;
            for (p, event) in [
                (middle, mouse::Event::CursorMoved { position: middle }),
                (middle, down),
                (end, mouse::Event::CursorMoved { position: end }),
            ] {
                send_mouse(&mut ui, &mut app, p, event);
            }
            assert!(app.canvas_pointer.held());
            assert_eq!(app.tab.erase_stroke, replace);

            let cursor = mouse::Cursor::Available(end);
            let mut messages = if replace {
                Vec::new()
            } else {
                let undo = press(
                    Key::Character("z".into()),
                    Code::KeyZ,
                    Modifiers::COMMAND,
                    Some("z"),
                );
                ui.event(&app, undo, cursor).1
            };
            if batched {
                messages.extend(ui.event(&app, Event::Mouse(up), cursor).1);
            }
            if replace {
                let doc = reshiki::document::Document::from_native_file(include_bytes!(
                    "../../../tests/fixtures/models3d/model-frame-methanol.rsk"
                ))
                .unwrap();
                app.target_tab();
                assert_eq!(app.tab.id, tab, "the blank tab must be reused");
                app.show_opened(doc, None);
            }
            apply(&mut app, messages);
            let restored = app.tab.doc.clone();
            if !batched {
                send_mouse(&mut ui, &mut app, end, up);
            }
            assert!(!app.tab.erase_stroke, "old stroke blocked the new file");
            assert!(!app.canvas_pointer.held());
            assert_eq!(app.tab.doc, restored);
            assert!(!app.tab.history.can_undo());
            if replace {
                assert_eq!(app.tab.doc.models.len(), 1);
                assert!(!app.tab.history.can_redo());
            } else {
                assert!(app.tab.doc.atoms.is_empty());
                assert!(app.tab.history.can_redo());
                let _ = app.update(Message::Redo);
                assert_eq!(app.tab.doc, original);
            }
        }
    }
}

#[test]
fn replacing_a_background_file_leaves_the_foreground_gesture_alone() {
    let (mut app, _) = App::new();
    let background = app.tab.id;
    app.add_tab();
    app.canvas_pointer.press();
    let scope = app.canvas_scope();
    app.in_tab(background, |app| {
        app.tab.erase_stroke = true;
        app.show_opened(Default::default(), None);
        assert!(!app.tab.erase_stroke);
    })
    .unwrap();
    assert_eq!(scope, app.canvas_scope());
    assert!(app.canvas_pointer.held());
}

#[tokio::test]
#[ignore = "Opt-in retained drawing UI with a history shortcut and release in one event batch"]
async fn history_precedes_a_batched_mouse_or_touch_bond_release() {
    use iced::touch;
    use iced_runtime::{UserInterface, user_interface::Cache};

    let mut ui = Ui::new().await;
    for (letter, code, modifiers) in [
        ("z", Code::KeyZ, Modifiers::COMMAND),
        ("z", Code::KeyZ, Modifiers::COMMAND | Modifiers::SHIFT),
        ("y", Code::KeyY, Modifiers::COMMAND),
    ] {
        if letter == "y" && !crate::platform::windows() {
            continue;
        }
        let key = Key::Character(letter.into());
        let history = shortcuts::key_message(&key, &key, modifiers).unwrap();
        let redo = matches!(history, Message::Redo);
        for finger in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.inspector_open = false;
            app.tool = Tool::Bond(1);
            let mut bounds = CanvasBounds(None);
            ui.inspect(&app, &mut bounds);
            let start = app.guides.paper(bounds.0.unwrap()).center();
            let right = start + iced::Vector::new(64., 0.);
            let down = mouse::Event::ButtonPressed(mouse::Button::Left);
            let up = mouse::Event::ButtonReleased(mouse::Button::Left);
            send_mouse(&mut ui, &mut app, start, down);
            send_mouse(
                &mut ui,
                &mut app,
                right,
                mouse::Event::CursorMoved { position: right },
            );
            send_mouse(&mut ui, &mut app, right, up);
            let horizontal = app.tab.doc.clone();
            assert_eq!(horizontal.bonds.len(), 1);
            if redo {
                let _ = app.update(Message::Undo);
            }

            let end = start + iced::Vector::new(0., 64.);
            let id = touch::Finger(1);
            let (begin, drag, release) = if finger {
                (
                    Event::Touch(touch::Event::FingerPressed {
                        id,
                        position: start,
                    }),
                    Event::Touch(touch::Event::FingerMoved { id, position: end }),
                    Event::Touch(touch::Event::FingerLifted { id, position: end }),
                )
            } else {
                (
                    Event::Mouse(down),
                    Event::Mouse(mouse::Event::CursorMoved { position: end }),
                    Event::Mouse(up),
                )
            };
            let shortcut = press(key.clone(), code, modifiers, None);
            let mut cache = Cache::new();
            for (point, events) in [
                (start, vec![begin]),
                (end, vec![drag]),
                (end, vec![shortcut, release]),
            ] {
                let mut retained =
                    UserInterface::build(app.view(), ui.viewport.size(), cache, &mut ui.renderer);
                let mut messages = Vec::new();
                let cursor = if finger {
                    mouse::Cursor::Unavailable
                } else {
                    mouse::Cursor::Available(point)
                };
                let (_, statuses) = retained.update(
                    &events,
                    cursor,
                    &mut ui.renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut messages,
                );
                cache = retained.into_cache();
                // Winit delivers widget messages for the entire batch before
                // shortcuts from the ignored-key subscription can arrive.
                if events.len() == 2 {
                    assert!(
                        messages
                            .iter()
                            .any(|m| matches!(m, Message::CanvasInput(..)))
                    );
                    if statuses[0] == iced::event::Status::Ignored {
                        messages.push(history.clone());
                    }
                }
                apply(&mut app, messages);
            }
            assert!(!app.canvas_pointer.held());
            if !redo {
                assert!(
                    app.tab.doc.atoms.is_empty(),
                    "Undo left a bond, finger={finger}"
                );
                assert!(!app.tab.history.can_undo());
                let _ = app.update(Message::Redo);
            }
            assert_eq!(app.tab.doc, horizontal, "redo={redo}, finger={finger}");
            assert!(!app.tab.history.can_redo());
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in drawing and Studio shortcuts delivered in one retained UI update"]
async fn history_and_tab_shortcuts_preserve_key_order() {
    use crate::app::{studio3d::Action as Studio, tabs};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::document::Point;

    let mut ui = Ui::new().await;
    for from_studio in [false, true] {
        for switch_first in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.inspector_open = false;
            let drawing = app.tab.id;
            let before = app.tab.doc.clone();
            let atom = app.tab.doc.add_atom("Ne", Point::default());
            app.changed(before);
            app.set_selection(vec![atom]);
            let _ = app.update(Message::Studio3d(Studio::OpenLinkedFromSelection));
            let studio = app.tab.id;
            for action in [
                Studio::SelectAtomFromList(0),
                Studio::SetAtomCoord(0, "2.5".into()),
                Studio::ApplyAtomCoords,
            ] {
                let _ = app.update(Message::Studio3d(action));
            }
            let (source, dest, switch) = if from_studio {
                (
                    studio,
                    drawing,
                    press(
                        Key::Character("1".into()),
                        Code::Digit1,
                        Modifiers::COMMAND,
                        None,
                    ),
                )
            } else {
                (
                    drawing,
                    studio,
                    press(
                        Key::Character("2".into()),
                        Code::Digit2,
                        Modifiers::COMMAND,
                        None,
                    ),
                )
            };
            let mut cache = Cache::new();
            for redo in [false, true] {
                let _ = app.update(Message::Tabs(tabs::Action::Select(source)));
                let mods = if redo {
                    Modifiers::COMMAND | Modifiers::SHIFT
                } else {
                    Modifiers::COMMAND
                };
                let history = press(Key::Character("z".into()), Code::KeyZ, mods, None);
                let mut events = [history, switch.clone()];
                if switch_first {
                    events.reverse();
                }
                let mut retained =
                    UserInterface::build(app.view(), ui.viewport.size(), cache, &mut ui.renderer);
                let mut messages = Vec::new();
                let (_, statuses) = retained.update(
                    &events,
                    mouse::Cursor::Unavailable,
                    &mut ui.renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut messages,
                );
                cache = retained.into_cache();
                // Ignored keys reach the subscription after the whole widget batch.
                assert_eq!(statuses, [iced::event::Status::Captured; 2]);
                apply(&mut app, messages);
                assert_eq!(app.tab.id, dest);
                let edited_studio = from_studio != switch_first;
                let paper = app.strip().find(|t| t.id == drawing).unwrap();
                let model = app
                    .strip()
                    .find(|t| t.id == studio)
                    .unwrap()
                    .studio3d
                    .as_ref()
                    .unwrap();
                assert_eq!(paper.doc.atoms.len(), usize::from(redo || edited_studio));
                assert_eq!(paper.history.can_redo(), !redo && !edited_studio);
                assert_eq!(model.can_undo(), redo || !edited_studio);
                assert_eq!(model.can_redo(), !redo && edited_studio);
            }
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real App widget tree edit-then-Undo ordering check"]
async fn edit_key_before_undo_in_one_batch_keeps_keypress_order() {
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut ui = Ui::new().await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.inspector_open = false;

    // Create a prior undoable edit so an overtaken Undo would revert it instead.
    let before = app.tab.doc.clone();
    let atom = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::default());
    app.changed(before);
    app.set_selection(vec![atom]);
    let after_first = app.tab.doc.clone();

    let n = press(
        Key::Character("n".into()),
        Code::KeyN,
        Modifiers::empty(),
        Some("n"),
    );
    let undo = press(
        Key::Character("z".into()),
        Code::KeyZ,
        Modifiers::COMMAND,
        None,
    );

    let mut retained = UserInterface::build(
        app.view(),
        ui.viewport.size(),
        Cache::new(),
        &mut ui.renderer,
    );
    let mut messages = Vec::new();
    let (_, statuses) = retained.update(
        &[n, undo],
        mouse::Cursor::Unavailable,
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    drop(retained);
    assert_eq!(statuses, [iced::event::Status::Captured; 2]);
    assert!(
        matches!(
            messages.as_slice(),
            [Message::ContextKey(key), Message::Undo] if key == "n"
        ),
        "{messages:?}"
    );
    apply(&mut app, messages);
    assert_eq!(app.tab.doc, after_first);
    assert_eq!(app.tab.doc.atom(atom).unwrap().element, "C");
    assert!(app.tab.history.can_undo() && app.tab.history.can_redo());
}

#[tokio::test]
#[ignore = "Opt-in real App widget tree Select All then Delete ordering check"]
async fn select_all_before_delete_in_one_batch_deletes_everything() {
    use iced_runtime::user_interface::{Cache, UserInterface};

    let mut ui = Ui::new().await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.inspector_open = false;

    let a = app
        .tab
        .doc
        .add_atom("C", reshiki::document::Point::new(0., 0.));
    let _b = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(40., 0.));
    app.set_selection(vec![a]);

    let select_all = press(
        Key::Character("a".into()),
        Code::KeyA,
        Modifiers::COMMAND,
        None,
    );
    let delete = press(
        Key::Named(Named::Delete),
        Code::Delete,
        Modifiers::empty(),
        None,
    );

    let mut retained = UserInterface::build(
        app.view(),
        ui.viewport.size(),
        Cache::new(),
        &mut ui.renderer,
    );
    let mut messages = Vec::new();
    let (_, statuses) = retained.update(
        &[select_all, delete],
        mouse::Cursor::Unavailable,
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    drop(retained);
    assert_eq!(statuses, [iced::event::Status::Captured; 2]);
    assert!(
        matches!(
            messages.as_slice(),
            [
                Message::SelectAll,
                Message::Shortcut(shortcuts::Action::DeleteKey)
            ]
        ),
        "{messages:?}"
    );
    apply(&mut app, messages);
    assert!(
        app.tab.doc.atoms.is_empty(),
        "Select All before Delete must delete every atom: {:?}",
        app.tab.doc.atoms
    );
}
