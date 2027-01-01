//! Exercise the selected-graphic controls in the actual App widget tree.
use super::{App, Message};
use crate::canvas::{Edit, Tool};
use iced::advanced::{
    renderer::Headless,
    widget::{Operation, operation},
};
use iced::keyboard::{
    self, Key, Modifiers,
    key::{Code, Named, Physical},
};
use iced::{Event, Rectangle, Size, mouse};
use iced_runtime::{UserInterface, user_interface::Cache};
use reshiki::accessibility::{Collect, FocusControl, Role, Snapshot, tree::NativeTree};
use reshiki::document::Point;
use reshiki::graphics::GraphicKind;

mod slab_tabs;

struct Ui {
    renderer: iced::Renderer,
    cache: Cache,
    size: Size,
}

impl Ui {
    async fn new(size: Size) -> Self {
        Self::with_backend(size, None).await
    }

    async fn with_backend(size: Size, backend: Option<&str>) -> Self {
        Self {
            renderer: <iced::Renderer as Headless>::new(
                iced::Font::with_name(reshiki::style::ui_font_family()),
                iced::Pixels(16.),
                backend,
            )
            .await
            .expect("headless renderer"),
            cache: Cache::new(),
            size,
        }
    }

    fn snapshot(&mut self, app: &App) -> Snapshot {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut collect = Collect::new(Rectangle::with_size(self.size));
        ui.operate(&self.renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot().clone();
        self.cache = ui.into_cache();
        assert!(
            snapshot.duplicate_ids.is_empty(),
            "duplicate accessibility IDs: {:?}",
            snapshot.duplicate_ids
        );
        NativeTree::default()
            .update(&snapshot, "ReShiki", Rectangle::with_size(self.size), 2.)
            .expect("selected graphics publish a valid native tree");
        snapshot
    }

    fn focus(&mut self, app: &App, id: &str) {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut focus: Box<dyn Operation> = Box::new(FocusControl::new(id));
        loop {
            ui.operate(&self.renderer, focus.as_mut());
            match focus.finish() {
                operation::Outcome::Chain(next) => focus = next,
                _ => break,
            }
        }
        self.cache = ui.into_cache();
        self.assert_focused(app, id);
    }

    #[track_caller]
    fn assert_focused(&mut self, app: &App, id: &str) {
        let snapshot = self.snapshot(app);
        let focused: Vec<_> = snapshot.nodes.iter().filter(|node| node.focused).collect();
        assert_eq!(focused.len(), 1, "expected one focused control: {id}");
        assert_eq!(focused[0].id, id);
        assert!(focused[0].visible_bounds.is_some(), "focus reveals {id}");
    }

    fn activate(&mut self, app: &App, id: &str) -> operation::Outcome<Message> {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut activate = super::activation(id.to_owned());
        ui.operate(&self.renderer, &mut operation::black_box(&mut activate));
        self.cache = ui.into_cache();
        activate.finish()
    }

    fn click(&mut self, app: &App, id: &str) -> Vec<Message> {
        self.focus(app, id);
        let snapshot = self.snapshot(app);
        let point = snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.visible_bounds)
            .expect("the focused button must be visible")
            .center();
        self.click_at(app, point)
    }

    fn click_at(&mut self, app: &App, point: iced::Point) -> Vec<Message> {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut messages = Vec::new();
        let (_, statuses) = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(point),
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        assert!(statuses.iter().all(|s| *s == iced::event::Status::Captured));
        self.cache = ui.into_cache();
        messages
    }

    fn set_value(&mut self, app: &App, id: &str, value: &str) -> operation::Outcome<Message> {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut edit = app.accessibility_set_value(id.to_owned(), value.into());
        ui.operate(&self.renderer, &mut operation::black_box(&mut edit));
        self.cache = ui.into_cache();
        edit.finish()
    }

    fn event(&mut self, app: &App, event: Event) -> (iced::event::Status, Vec<Message>) {
        let mut ui = UserInterface::build(
            app.view(),
            self.size,
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut messages = Vec::new();
        let (_, statuses) = ui.update(
            std::slice::from_ref(&event),
            mouse::Cursor::Unavailable,
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        self.cache = ui.into_cache();
        let status = statuses[0];
        // Match the app's ignored-key subscription after real widget/overlay
        // dispatch. In particular, Escape returns from EditPoints to Select.
        if status == iced::event::Status::Ignored
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }) = &event
            && let Some(message) = crate::app::shortcuts::key_message(key, modified_key, *modifiers)
        {
            messages.push(message);
        }
        (status, messages)
    }

    async fn run_task(&mut self, app: &mut App, task: iced::Task<Message>) {
        use iced::futures::StreamExt;
        let mut tasks = std::collections::VecDeque::from([task]);
        while let Some(task) = tasks.pop_front() {
            let Some(mut stream) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while let Some(action) = stream.next().await {
                match action {
                    iced_runtime::Action::Output(message) => tasks.push_back(app.update(message)),
                    iced_runtime::Action::Widget(mut operation) => {
                        let mut ui = UserInterface::build(
                            app.view(),
                            self.size,
                            std::mem::take(&mut self.cache),
                            &mut self.renderer,
                        );
                        loop {
                            ui.operate(&self.renderer, operation.as_mut());
                            match operation.finish() {
                                operation::Outcome::Chain(next) => operation = next,
                                _ => break,
                            }
                        }
                        self.cache = ui.into_cache();
                    }
                    _ => {}
                }
            }
        }
    }

    async fn f6(&mut self, app: &mut App, backwards: bool) {
        let modifiers = if backwards {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        let (status, messages) = self.event(app, key(Named::F6, modifiers, false));
        assert_eq!(status, iced::event::Status::Captured);
        assert!(
            matches!(messages.as_slice(), [Message::Commands(crate::app::command_palette::Action::FocusActions(value))] if *value == backwards)
        );
        for message in messages {
            let task = app.update(message);
            self.run_task(app, task).await;
        }
    }

    fn tab(&mut self, app: &App, backwards: bool) {
        let modifiers = if backwards {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        self.modifiers(app, modifiers);
        let (status, messages) = self.event(app, key(Named::Tab, modifiers, false));
        assert_eq!(status, iced::event::Status::Captured);
        assert!(messages.is_empty(), "Tab only changes focus");
        assert!(
            self.event(app, release(Key::Named(Named::Tab), Code::Tab, modifiers))
                .1
                .is_empty()
        );
        self.modifiers(app, Modifiers::empty());
    }

    fn modifiers(&mut self, app: &App, modifiers: Modifiers) {
        let (_, messages) = self.event(
            app,
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)),
        );
        assert!(
            messages.is_empty(),
            "modifier changes only update key state"
        );
    }

    fn command(
        &mut self,
        app: &App,
        text: &str,
        code: Code,
    ) -> (iced::event::Status, Vec<Message>) {
        self.modifiers(app, Modifiers::COMMAND);
        let result = self.event(app, character(text, code, Modifiers::COMMAND));
        assert!(
            self.event(
                app,
                release(Key::Character(text.into()), code, Modifiers::COMMAND),
            )
            .1
            .is_empty()
        );
        self.modifiers(app, Modifiers::empty());
        result
    }

    fn enter_once(&mut self, app: &App, tool: Tool) -> Message {
        let message = self.activate_focused(app);
        assert!(matches!(&message, Message::Tool(actual) if *actual == tool));
        message
    }

    fn activate_focused(&mut self, app: &App) -> Message {
        let (status, mut messages) = self.event(app, key(Named::Enter, Modifiers::empty(), false));
        assert_eq!(status, iced::event::Status::Captured);
        assert_eq!(
            messages.len(),
            1,
            "Enter activates the control exactly once"
        );
        let (status, repeats) = self.event(app, key(Named::Enter, Modifiers::empty(), true));
        assert_eq!(status, iced::event::Status::Captured);
        assert!(repeats.is_empty(), "held Enter does not activate again");
        let release = Event::Keyboard(keyboard::Event::KeyReleased {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: Physical::Code(Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
        });
        assert!(self.event(app, release).1.is_empty());
        messages.remove(0)
    }

    fn type_width(&mut self, app: &mut App, id: &str) {
        self.focus(app, id);
        let (status, messages) = self.command(app, "a", Code::KeyA);
        assert_eq!(status, iced::event::Status::Captured);
        assert!(
            messages.is_empty(),
            "Select All only selects the input text"
        );
        for (text, code) in [
            ("1", Code::Digit1),
            (".", Code::Period),
            ("5", Code::Digit5),
        ] {
            let (status, messages) = self.event(app, character(text, code, Modifiers::empty()));
            assert_eq!(status, iced::event::Status::Captured);
            assert_eq!(messages.len(), 1);
            assert!(matches!(
                messages[0],
                Message::ArrowAction(crate::app::arrows::Action::Number(
                    crate::app::arrows::Field::Line,
                    _
                )) | Message::Graphics(crate::app::graphics::Action::Width(_))
            ));
            for message in messages {
                let _ = app.update(message);
            }
        }
        let snapshot = self.snapshot(app);
        let field = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
        assert_eq!(field.value.as_deref(), Some("1.5"));
    }

    fn undo(&mut self, app: &mut App) {
        let (_, messages) = self.command(app, "z", Code::KeyZ);
        assert_eq!(messages.len(), 1);
        assert!(matches!(messages[0], Message::Undo));
        for message in messages {
            let _ = app.update(message);
        }
    }
}

fn release(key: Key, code: Code, modifiers: Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyReleased {
        modified_key: key.clone(),
        key,
        physical_key: Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
    })
}

fn character(text: &str, code: Code, modifiers: Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(text.into()),
        modified_key: Key::Character(text.into()),
        physical_key: Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
        text: modifiers.is_empty().then(|| text.into()),
        repeat: false,
    })
}

fn key(named: Named, modifiers: Modifiers, repeat: bool) -> Event {
    let code = match named {
        Named::Tab => Code::Tab,
        Named::Enter => Code::Enter,
        Named::Delete => Code::Delete,
        Named::Escape => Code::Escape,
        Named::F1 => Code::F1,
        Named::F6 => Code::F6,
        _ => unreachable!("unsupported test key"),
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(named),
        modified_key: Key::Named(named),
        physical_key: Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat,
    })
}

fn selected_graphic(kind: GraphicKind, size: Size) -> App {
    let (mut app, _) = App::new();
    app.viewport = size;
    let drawn = if kind == GraphicKind::Path {
        GraphicKind::Curve
    } else {
        kind
    };
    let _ = app.update(Message::Tool(Tool::Graphic(drawn)));
    let _ = app.update(Message::Canvas(Edit::Graphic(
        Point::new(-60., -30.),
        Point::new(60., 30.),
        false,
    )));
    if kind == GraphicKind::Path {
        let id = app.tab.selected[0];
        let _ = app.update(Message::Tool(Tool::EditPoints));
        let _ = app.update(Message::Canvas(Edit::GraphicPoint(
            id,
            1,
            Point::new(20., -50.),
        )));
        let _ = app.update(Message::Tool(Tool::Select));
    }
    assert_eq!(app.tool, Tool::Select);
    assert_eq!(app.tab.selected.len(), 1);
    assert_eq!(app.tab.doc.graphics[0].kind, kind);
    app
}

#[tokio::test]
#[ignore = "Opt-in real table Properties accessibility and Undo regression"]
async fn table_cell_controls_publish_native_actions_and_keep_the_explicit_target() {
    use crate::app::tables::{Action, CellAction};
    use reshiki::graphics::table::Membership;
    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    let mut app = selected_graphic(GraphicKind::Table, size);
    let snapshot = ui.snapshot(&app);
    let cell = snapshot
        .nodes
        .iter()
        .find(|n| n.id == "table-active-cell")
        .unwrap();
    assert_eq!(cell.value.as_deref(), Some("1"));
    let operation::Outcome::Some(message) = ui.set_value(&app, "table-active-cell", "2") else {
        panic!("The native cell selector must accept a cell value");
    };
    assert!(matches!(
        message,
        Message::Table(Action::Edit(_, CellAction::Cell(2)))
    ));
    let _ = app.update(message);
    let before = app.tab.doc.clone();
    let operation::Outcome::Some(message) = ui.set_value(&app, "table-cell-text", "Editable cell")
    else {
        panic!("The cell text control must accept text");
    };
    let _ = app.update(message);
    assert_eq!(app.tab.doc, before);
    let operation::Outcome::Some(message) = ui.activate(&app, "table-cell-add-text") else {
        panic!("Add text must have a native action");
    };
    let _ = app.update(message);
    let caption = app.tab.doc.annotations.last().unwrap();
    assert_eq!(
        Membership::new(&app.tab.doc)
            .unwrap()
            .cell_of(caption.id)
            .unwrap()
            .cell,
        2
    );
    ui.undo(&mut app);
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
#[ignore = "Opt-in real table Apply pointer/native action after an inline caption edit"]
async fn table_apply_mouse_and_native_action_finish_the_caption_and_apply_in_one_activation() {
    use crate::app::{
        inline_text,
        tables::{Action, CellAction},
    };
    for pointer in [false, true] {
        let size = Size::new(1280., 820.);
        let mut ui = Ui::new(size).await;
        let mut app = selected_graphic(GraphicKind::Table, size);
        let target = app.table_target().unwrap();
        let _ = app.update(Message::Table(Action::Edit(
            target,
            CellAction::Text("Cell".into()),
        )));
        let _ = app.update(Message::Table(Action::Edit(target, CellAction::AddText)));
        let caption = app.tab.doc.annotations.last().unwrap().id;
        let operation::Outcome::Some(message) = ui.set_value(&app, "table-cell-width", "1.2")
        else {
            panic!("The actual border-width input must accept text");
        };
        let _ = app.update(message);
        let _ = app.update(Message::Canvas(Edit::BeginText(caption)));
        let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
            "Changed cell".into(),
        )));
        assert!(app.tab.inline_changed());
        let before = app.tab.doc.clone();
        let caption_only = app.inline_candidate().unwrap();
        let frames = app.tab.history.frames();
        ui.focus(&app, "table-cell-width-apply");
        let messages = if pointer {
            ui.click(&app, "table-cell-width-apply")
        } else {
            let operation::Outcome::Some(message) = ui.activate(&app, "table-cell-width-apply")
            else {
                panic!("The actual Apply button must publish a native action");
            };
            vec![message]
        };
        assert_eq!(messages.len(), 1);
        assert!(matches!(
            messages[0],
            Message::Table(Action::Edit(_, CellAction::ApplyWidth))
        ));
        for message in messages {
            let _ = app.update(message);
        }
        assert!(!app.error, "{}", app.status);
        assert!(app.tab.inline_text.is_none());
        assert_eq!(app.tab.history.frames(), frames + 2);
        assert_eq!(app.tab.doc.annotations.last().unwrap().text, "Changed cell");
        assert!(
            app.tab.doc.graphics[0]
                .table
                .as_ref()
                .unwrap()
                .cell(1)
                .unwrap()
                .borders
                .iter()
                .all(|b| b.width_pt == 1.2)
        );
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, caption_only);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, before);
    }
}

#[tokio::test]
#[ignore = "Opt-in real command palette accessibility and input regression"]
async fn command_palette_unavailable_rows_publish_disabled_state_and_reason() {
    use crate::app::command_palette::Action;
    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    app.viewport = size;
    app.tab.busy = false;
    let _ = app.update(Message::Commands(Action::Open));
    let _ = app.update(Message::Commands(Action::Query("copy nmr report".into())));
    let before = app.tab.doc.clone();
    let snapshot = ui.snapshot(&app);
    let row = snapshot
        .nodes
        .iter()
        .find(|node| node.id.starts_with("command-palette-row-"))
        .expect("Copy NMR report row");
    assert_eq!(row.role, Role::Button);
    assert!(!row.enabled);
    assert_eq!(
        row.name,
        "Copy NMR report, Analyze, unavailable: Predict NMR first"
    );
    let field = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "command-palette-search")
        .unwrap();
    assert_eq!(
        field.name,
        "Run a command; 1 result; selected Copy NMR report, Analyze, unavailable: Predict NMR first; Choose a command to run"
    );

    // Its click action still explains the refusal without closing the palette.
    let mut view = UserInterface::build(
        app.view(),
        size,
        std::mem::take(&mut ui.cache),
        &mut ui.renderer,
    );
    let mut messages = vec![];
    let _ = view.update(
        &[
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
        mouse::Cursor::Available(row.bounds.center()),
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    ui.cache = view.into_cache();
    assert_eq!(messages.len(), 1);
    assert!(matches!(messages[0], Message::Commands(Action::Run(_))));
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.commands.open);
    assert_eq!(app.status, "Predict NMR first");

    ui.focus(&app, "command-palette-search");
    let (_, messages) = ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
    assert_eq!(messages.len(), 1);
    assert!(matches!(messages[0], Message::Commands(Action::Submit)));
    for message in messages {
        let _ = app.update(message);
    }
    assert!(app.commands.open);
    assert_eq!(app.status, "Predict NMR first");
    assert_eq!(app.tab.doc, before);
}

#[tokio::test]
#[ignore = "Opt-in real mechanism geometry button metadata and action regression"]
async fn mechanism_geometry_buttons_publish_native_actions_and_one_keyboard_undo() {
    use crate::app::arrows::Action;
    use reshiki::document::Document;
    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    for (id, label) in [
        ("arrow.reverse", "Reverse"),
        ("arrow.flip-bend", "Flip bend"),
        ("arrow.straighten", "Straighten"),
    ] {
        ui.cache = Cache::new();
        let (mut app, _) = App::new();
        app.viewport = size;
        app.tab.doc = Document::from_native_file(include_bytes!(
            "../../../tests/fixtures/mechanism-curvature-91/after.rsk"
        ))
        .unwrap();
        app.tab.saved = app.tab.doc.clone();
        let _ = app.update(Message::Canvas(Edit::Select(vec![101])));
        let before = app.tab.doc.clone();
        let snapshot = ui.snapshot(&app);
        let button = snapshot.nodes.iter().find(|node| node.id == id).expect(id);
        assert_eq!(button.name, label);
        assert_eq!(button.role, Role::Button);
        assert!(button.enabled);
        let operation::Outcome::Some(native_message) = ui.activate(&app, id) else {
            panic!("native activation publishes {id}")
        };
        assert!(matches!(
            (&native_message, id),
            (Message::ArrowAction(Action::Reverse), "arrow.reverse")
                | (Message::ArrowAction(Action::Flip), "arrow.flip-bend")
                | (Message::ArrowAction(Action::Straighten), "arrow.straighten")
        ));
        assert_eq!(
            app.tab.doc, before,
            "collecting or activating metadata alone does not edit"
        );
        ui.focus(&app, id);
        let message = ui.activate_focused(&app);
        assert_eq!(
            std::mem::discriminant(&message),
            std::mem::discriminant(&native_message)
        );
        assert!(matches!(
            (&message, id),
            (Message::ArrowAction(Action::Reverse), "arrow.reverse")
                | (Message::ArrowAction(Action::Flip), "arrow.flip-bend")
                | (Message::ArrowAction(Action::Straighten), "arrow.straighten")
        ));
        let _ = app.update(message);
        assert_ne!(app.tab.doc, before);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(app.tab.doc.arrows[1], before.arrows[1]);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, before, "one geometry action is one Undo");
    }
}

#[tokio::test]
#[ignore = "Opt-in real pen controls accessibility and keyboard regression"]
async fn pen_node_buttons_publish_actions_and_keyboard_insert_is_one_undo() {
    let size = Size::new(1280., 1000.);
    let mut ui = Ui::new(size).await;
    let mut app = selected_graphic(GraphicKind::Path, size);
    let _ = app.update(Message::Graphics(crate::app::graphics::Action::Path(
        crate::app::graphics::path::Action::Node(0),
    )));
    let snapshot = ui.snapshot(&app);
    // New path and Finish belong to the Pen path tool; with the Select
    // tool, the tool palette starts a path and nothing needs finishing.
    for id in ["pen-new", "pen-finish"] {
        assert!(snapshot.nodes.iter().all(|node| node.id != id), "{id}");
    }
    for id in [
        "pen-insert",
        "pen-delete",
        "pen-straight",
        "pen-curved",
        "pen-close",
        "pen-continue",
    ] {
        let node = snapshot.nodes.iter().find(|node| node.id == id).expect(id);
        assert_eq!(node.role, Role::Button);
        assert!(!node.name.is_empty());
    }
    assert!(
        !snapshot
            .nodes
            .iter()
            .find(|node| node.id == "pen-delete")
            .unwrap()
            .enabled
    );
    assert!(
        !snapshot
            .nodes
            .iter()
            .find(|node| node.id == "pen-close")
            .unwrap()
            .enabled
    );
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    ui.focus(&app, "pen-insert");
    assert_eq!(
        app.tab.revision, revision,
        "focus alone never edits the path"
    );
    let message = ui.activate_focused(&app);
    assert!(matches!(
        message,
        Message::Graphics(crate::app::graphics::Action::Path(
            crate::app::graphics::path::Action::Insert
        ))
    ));
    let _ = app.update(message);
    assert_eq!(
        app.tab.doc.graphics[0]
            .path_handles()
            .unwrap()
            .iter()
            .filter(|handle| handle.node)
            .count(),
        3
    );
    ui.undo(&mut app);
    assert_eq!(app.tab.doc, before, "one keyboard insert is one Undo");
    let _ = app.update(Message::Tool(Tool::Graphic(GraphicKind::Path)));
    let snapshot = ui.snapshot(&app);
    for id in ["pen-new", "pen-finish"] {
        let node = snapshot.nodes.iter().find(|node| node.id == id).expect(id);
        assert_eq!(node.role, Role::Button);
        assert!(node.enabled);
    }
}

#[tokio::test]
#[ignore = "Opt-in real pen Continue activation and append regression"]
async fn pen_continue_native_activation_preserves_select_and_edit_points_targets() {
    use crate::app::graphics::{Action, path::Action as PathAction};
    use crate::canvas::pen::Stroke;
    let size = Size::new(1280., 1000.);
    let mut ui = Ui::new(size).await;
    for tool in [Tool::Select, Tool::EditPoints] {
        ui.cache = Cache::new();
        let mut app = selected_graphic(GraphicKind::Path, size);
        let id = app.tab.selected[0];
        let _ = app.update(Message::Tool(tool));
        let _ = app.update(Message::Graphics(Action::Path(PathAction::Node(0))));
        let point = app.tab.path_point;
        let before = app.tab.doc.clone();
        let tab = app.tab.id;
        let tabs = app.tabs.background.len();
        let snapshot = ui.snapshot(&app);
        let button = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "pen-continue")
            .unwrap();
        assert_eq!(button.role, Role::Button);
        assert!(button.enabled);
        let operation::Outcome::Some(message) = ui.activate(&app, "pen-continue") else {
            panic!("native Continue activation publishes its action")
        };
        assert!(matches!(
            message,
            Message::Graphics(Action::Path(PathAction::Continue))
        ));
        let _ = app.update(message);
        assert_eq!(app.tool, Tool::Graphic(GraphicKind::Path));
        assert_eq!(app.tab.selected, vec![id]);
        assert_eq!(app.tab.path_point, point);
        assert_eq!(app.tab.doc, before, "Continue only changes the active tool");
        let _ = app.update(Message::Canvas(Edit::PenSegment(Stroke {
            start: Point::new(150., 50.),
            end: Point::new(150., 50.),
            dragged: false,
            close: false,
        })));
        let after = app.tab.doc.clone();
        assert_eq!(after.graphics.len(), 1);
        assert_eq!(after.graphics[0].id, id);
        assert_eq!(
            after.graphics[0].path.len(),
            before.graphics[0].path.len() + 1
        );
        assert_eq!(app.tab.id, tab);
        assert_eq!(app.tabs.background.len(), tabs);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, before, "one appended node is one Undo");
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, after);
    }
}

#[tokio::test]
#[ignore = "Opt-in real selected-graphic keyboard and accessibility regression"]
async fn selected_arc_and_curve_point_controls_are_reachable_and_exit_without_editing() {
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let mut ui = Ui::new(size).await;
        for kind in [GraphicKind::Arc, GraphicKind::Curve, GraphicKind::Path] {
            ui.cache = Cache::new();
            let mut app = selected_graphic(kind, size);
            let drawing = app.tab.doc.clone();
            let selected = app.tab.selected.clone();
            let revision = app.tab.revision;
            let (entry_id, entry_name) = if kind == GraphicKind::Arc {
                ("arc-edit-endpoints", "Edit arc endpoints")
            } else {
                ("curve-edit-points", "Edit curve points")
            };
            let snapshot = ui.snapshot(&app);
            let entry = snapshot
                .nodes
                .iter()
                .find(|node| node.id == entry_id)
                .unwrap();
            assert_eq!(entry.name, entry_name);
            assert_eq!(entry.role, Role::Button);
            assert!(entry.enabled);
            assert!(
                !snapshot
                    .nodes
                    .iter()
                    .any(|node| node.id == "edit-points-done")
            );

            if kind == GraphicKind::Arc {
                ui.focus(&app, "arc-start");
                ui.tab(&app, false);
                ui.assert_focused(&app, "arc-sweep");
                ui.tab(&app, false);
                ui.assert_focused(&app, entry_id);
                ui.tab(&app, true);
                ui.assert_focused(&app, "arc-sweep");
                ui.tab(&app, false);
            } else {
                ui.focus(&app, entry_id);
                ui.tab(&app, true);
                ui.tab(&app, false);
            }
            ui.assert_focused(&app, entry_id);
            let message = ui.enter_once(&app, Tool::EditPoints);
            let _ = app.update(message);
            assert_eq!(app.tool, Tool::EditPoints);
            let editing = ui.snapshot(&app);
            assert!(!editing.nodes.iter().any(|node| node.id == entry_id));
            let done = editing
                .nodes
                .iter()
                .find(|node| node.id == "edit-points-done")
                .unwrap();
            assert_eq!(done.name, "Finish editing points");
            assert_eq!(done.role, Role::Button);
            assert!(done.enabled);
            ui.focus(&app, "edit-points-done");
            ui.tab(&app, true);
            ui.tab(&app, false);
            ui.assert_focused(&app, "edit-points-done");
            let message = ui.enter_once(&app, Tool::Select);
            let _ = app.update(message);
            assert_eq!(app.tool, Tool::Select);

            // The same live native activation re-enters the mode. A foreground
            // dialog hides both point controls and cannot activate the Done below.
            let operation::Outcome::Some(message) = ui.activate(&app, entry_id) else {
                panic!("native activation must find the selected-graphic entry");
            };
            assert!(matches!(message, Message::Tool(Tool::EditPoints)));
            let _ = app.update(message);
            let _ = app.update(Message::ToggleHelp);
            let modal = ui.snapshot(&app);
            super::renderer_tests::assert_keys_palette(&modal);
            assert!(matches!(
                ui.activate(&app, entry_id),
                operation::Outcome::None
            ));
            assert!(matches!(
                ui.activate(&app, "edit-points-done"),
                operation::Outcome::None
            ));
            let (_, messages) = ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
            assert_eq!(messages.len(), 1);
            for message in messages {
                let _ = app.update(message);
            }
            assert!(!app.help_open);
            assert_eq!(
                app.tool,
                Tool::EditPoints,
                "Escape first closes the foreground"
            );
            ui.focus(&app, "edit-points-done");
            let (_, messages) = ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
            assert_eq!(messages.len(), 1);
            assert!(matches!(messages[0], Message::Escape));
            for message in messages {
                let _ = app.update(message);
            }
            assert_eq!(app.tool, Tool::Select);
            assert_eq!(app.tab.doc, drawing);
            assert_eq!(app.tab.selected, selected);
            assert_eq!(app.tab.revision, revision);
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real selected-arrow and graphic width input regression"]
async fn selected_width_fields_publish_units_and_apply_one_undo_step() {
    use crate::app::arrows::{Action, Field};
    use reshiki::document::Document;

    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let mut ui = Ui::new(size).await;
        for selected in [vec![10], vec![1, 2, 3, 10, 20]] {
            ui.cache = Cache::new();
            let (mut app, _) = App::new();
            app.viewport = size;
            app.tab.doc = Document::from_json(include_bytes!(
                "../../../tests/fixtures/ui-declutter/mixed-arrow-width.rsk"
            ))
            .unwrap();
            app.tab.saved = app.tab.doc.clone();
            let _ = app.update(Message::Canvas(Edit::Select(selected.clone())));
            let before = app.tab.doc.clone();
            assert!(!app.tab.history.can_undo());
            let snapshot = ui.snapshot(&app);
            let field = snapshot
                .nodes
                .iter()
                .find(|node| node.id == "arrow-line-width")
                .unwrap();
            assert_eq!(field.name, "Arrow line width (pt)");
            assert_eq!(field.role, Role::TextInput);
            assert_eq!(field.value.as_deref(), Some("1.2"));
            assert!(field.enabled);
            if selected.contains(&20) {
                let graphic = snapshot
                    .nodes
                    .iter()
                    .find(|node| node.id == "graphic-line-width")
                    .unwrap();
                assert_eq!(graphic.name, "Graphic line width (pt)");
                assert_eq!(graphic.value.as_deref(), Some("0.3"));
            }

            ui.type_width(&mut app, "arrow-line-width");
            assert_eq!(app.tab.doc, before, "typing only changes the width draft");
            assert!(!app.tab.history.can_undo());
            let (status, messages) = ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
            assert_eq!(status, iced::event::Status::Captured);
            assert_eq!(messages.len(), 1);
            assert!(matches!(
                messages[0],
                Message::ArrowAction(Action::ApplyNumber(Field::Line))
            ));
            for message in messages {
                let _ = app.update(message);
            }
            assert!(!app.error, "{}", app.status);
            let mut expected = before.clone();
            expected
                .arrows
                .iter_mut()
                .find(|arrow| arrow.id == 10)
                .unwrap()
                .style
                .as_mut()
                .unwrap()
                .width_pt = 1.5;
            assert_eq!(
                app.tab.doc, expected,
                "only the selected arrow width changes"
            );
            assert_eq!(app.tab.doc.bonds, before.bonds);
            assert_eq!(app.tab.doc.drawing_style, before.drawing_style);
            assert_eq!(app.tab.selected, selected);
            ui.undo(&mut app);
            assert_eq!(app.tab.doc, before);
            assert_eq!(app.tab.selected, selected);
            assert!(
                !app.tab.history.can_undo(),
                "one Enter produces one Undo step"
            );
        }

        ui.cache = Cache::new();
        let mut app = selected_graphic(GraphicKind::Arc, size);
        let before = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        let snapshot = ui.snapshot(&app);
        let field = snapshot
            .nodes
            .iter()
            .find(|node| node.id == "graphic-line-width")
            .unwrap();
        assert_eq!(field.name, "Graphic line width (pt)");
        assert_eq!(field.role, Role::TextInput);
        assert_eq!(field.value.as_deref(), Some("0.6"));
        assert!(field.enabled);
        ui.type_width(&mut app, "graphic-line-width");
        assert_eq!(app.tab.doc, before);
        let (status, messages) = ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
        assert_eq!(status, iced::event::Status::Captured);
        assert_eq!(messages.len(), 1);
        assert!(matches!(
            messages[0],
            Message::Graphics(crate::app::graphics::Action::ApplyWidth)
        ));
        for message in messages {
            let _ = app.update(message);
        }
        let mut expected = before.clone();
        expected.graphics[0].style.width_pt = 1.5;
        assert_eq!(app.tab.doc, expected);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, selected);
    }
}

#[tokio::test]
#[ignore = "Opt-in real path arrowhead input accessibility and edit regression"]
async fn path_head_fields_publish_ids_and_support_native_edits() {
    use crate::app::graphics::{Action, HeadField};

    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let mut ui = Ui::new(size).await;
        for kind in [GraphicKind::Curve, GraphicKind::Path] {
            ui.cache = Cache::new();
            let mut app = selected_graphic(kind, size);
            app.tab.history = Default::default();
            let before = app.tab.doc.clone();
            let selected = app.tab.selected.clone();
            for (id, name, field) in [
                ("graphic-head-length", "Head length (pt)", HeadField::Length),
                (
                    "graphic-head-width",
                    "Head half-width (pt)",
                    HeadField::Width,
                ),
                ("graphic-head-notch", "Head notch (0–0.9)", HeadField::Notch),
            ] {
                let snapshot = ui.snapshot(&app);
                let node = snapshot.nodes.iter().find(|node| node.id == id).expect(id);
                assert_eq!(node.name, name);
                assert_eq!(node.role, Role::TextInput);
                assert!(node.enabled);
                assert_eq!(
                    node.value.as_deref(),
                    Some(app.tab.path_head_inputs[field as usize].as_str())
                );
                ui.focus(&app, id);
                let operation::Outcome::Some(message) = ui.set_value(&app, id, "0.75") else {
                    panic!("native edit must find {id}");
                };
                assert!(matches!(
                    &message,
                    Message::Graphics(Action::HeadNumber(actual, value))
                        if *actual as usize == field as usize && value == "0.75"
                ));
                let _ = app.update(message);
                assert_eq!(app.tab.doc, before, "native edits only update the draft");
                assert!(!app.tab.history.can_undo());
                assert_eq!(
                    ui.snapshot(&app)
                        .nodes
                        .iter()
                        .find(|node| node.id == id)
                        .unwrap()
                        .value
                        .as_deref(),
                    Some("0.75")
                );

                let (status, messages) =
                    ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
                assert_eq!(status, iced::event::Status::Captured);
                assert_eq!(messages.len(), 1);
                assert!(matches!(
                    messages[0],
                    Message::Graphics(Action::ApplyHeadNumber(actual))
                        if actual as usize == field as usize
                ));
                for message in messages {
                    let _ = app.update(message);
                }
                assert!(!app.error, "{}", app.status);
                let mut expected = before.clone();
                let mut heads = expected.graphics[0].heads.unwrap_or_default();
                match field {
                    HeadField::Length => heads.head_length_pt = 0.75,
                    HeadField::Width => heads.head_width_pt = 0.75,
                    HeadField::Notch => heads.head_notch = 0.75,
                }
                expected.graphics[0].heads = Some(heads);
                assert_eq!(app.tab.doc, expected);
                ui.undo(&mut app);
                assert_eq!(app.tab.doc, before);
                assert_eq!(app.tab.selected, selected);
                assert!(
                    !app.tab.history.can_undo(),
                    "one Enter creates one Undo step"
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real Help open/close focus and input-selection regression"]
async fn help_returns_keyboard_focus_and_preserves_the_underlying_input_selection() {
    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let mut ui = Ui::new(size).await;
        let mut app = selected_graphic(GraphicKind::Arc, size);
        let drawing = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        let revision = app.tab.revision;

        ui.focus(&app, "help-open");
        ui.tab(&app, false);
        let next = ui
            .snapshot(&app)
            .nodes
            .into_iter()
            .find(|node| node.focused)
            .expect("Tab after Help reaches a control")
            .id;
        assert_ne!(next, "header-about");
        ui.focus(&app, "help-open");
        let before = ui.snapshot(&app);
        let bounds = |snapshot: &Snapshot| {
            snapshot
                .nodes
                .iter()
                .map(|node| (node.id.clone(), node.bounds, node.visible_bounds))
                .collect::<Vec<_>>()
        };

        for close_with_button in [false, true] {
            let message = ui.activate_focused(&app);
            assert!(matches!(message, Message::ToggleHelp));
            let task = app.update(message);
            ui.run_task(&mut app, task).await;
            assert!(app.help_open);
            let modal = ui.snapshot(&app);
            super::renderer_tests::assert_keys_palette(&modal);
            assert!(matches!(
                ui.activate(&app, "help-open"),
                operation::Outcome::None
            ));
            assert!(matches!(
                ui.activate(&app, "arc-edit-endpoints"),
                operation::Outcome::None
            ));

            // F6 traverses the shared surface's actions, including wrapping and
            // reverse traversal, without unfocusing the inert opener underneath.
            ui.assert_focused(&app, "help-search");
            for id in ["help-about", "help-examples", "help-search", "help-about"] {
                ui.f6(&mut app, false).await;
                ui.assert_focused(&app, id);
            }
            ui.f6(&mut app, true).await;
            ui.assert_focused(&app, "help-search");
            ui.f6(&mut app, true).await;
            ui.assert_focused(&app, "help-examples");
            let message = if close_with_button {
                ui.focus(&app, "command-palette-close");
                ui.activate_focused(&app)
            } else {
                let (status, mut messages) =
                    ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
                assert_eq!(status, iced::event::Status::Captured);
                assert_eq!(messages.len(), 1);
                messages.remove(0)
            };
            assert!(matches!(
                message,
                Message::ToggleHelp | Message::Commands(crate::app::command_palette::Action::Close)
            ));
            let _ = app.update(message);
            assert!(!app.help_open);
            ui.assert_focused(&app, "help-open");
            assert_eq!(bounds(&ui.snapshot(&app)), bounds(&before));
            ui.tab(&app, false);
            ui.assert_focused(&app, &next);
            ui.tab(&app, true);
            ui.assert_focused(&app, "help-open");
            assert_eq!(app.tab.doc, drawing);
            assert_eq!(app.tab.selected, selected);
            assert_eq!(app.tab.revision, revision);
        }

        // F1 is also available while an input owns the keyboard. Preserve its
        // actual selection, not just a semantic focus flag or its draft value.
        ui.type_width(&mut app, "graphic-line-width");
        assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
        let (_, mut messages) = ui.event(&app, key(Named::F1, Modifiers::empty(), false));
        assert_eq!(messages.len(), 1);
        let message = messages.remove(0);
        assert!(matches!(message, Message::ToggleHelp));
        let task = app.update(message);
        ui.run_task(&mut app, task).await;
        assert!(app.help_open);
        ui.assert_focused(&app, "help-search");
        ui.f6(&mut app, false).await;
        ui.assert_focused(&app, "help-about");
        let (_, mut messages) = ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
        assert_eq!(messages.len(), 1);
        let message = messages.remove(0);
        assert!(matches!(message, Message::ToggleHelp));
        let _ = app.update(message);
        ui.assert_focused(&app, "graphic-line-width");
        let (status, mut messages) =
            ui.event(&app, character("2", Code::Digit2, Modifiers::empty()));
        assert_eq!(status, iced::event::Status::Captured);
        assert_eq!(messages.len(), 1);
        let message = messages.remove(0);
        assert!(
            matches!(&message, Message::Graphics(crate::app::graphics::Action::Width(value)) if value == "2")
        );
        let _ = app.update(message);
        assert_eq!(app.tab.graphic_width_input, "2");
        assert_eq!(app.tab.doc, drawing);
        assert_eq!(app.tab.selected, selected);
        assert_eq!(app.tab.revision, revision);
    }
}

#[tokio::test]
#[ignore = "Opt-in real Import, Export and Arrange popup focus-return regression"]
async fn changed_popovers_keep_the_keyboard_opener_focused_after_closing() {
    use crate::app::{InspectorTab, inspector};

    for size in [Size::new(1280., 820.), crate::MIN_DESKTOP_SIZE] {
        let mut ui = Ui::new(size).await;
        for popup in ["import", "export", "arrange"] {
            ui.cache = Cache::new();
            let mut app = selected_graphic(GraphicKind::Arc, size);
            let (opener, prefix) = match popup {
                "import" => {
                    app.inspector_tab = InspectorTab::Import;
                    app.imports.set_text("CCO");
                    ("import-insert-menu", "import-replace")
                }
                "export" => {
                    app.inspector_tab = InspectorTab::Export;
                    ("export-figure-format", "figure-format-")
                }
                _ => {
                    let snapshot = ui.snapshot(&app);
                    let opener = if snapshot
                        .nodes
                        .iter()
                        .any(|node| node.id == "arrange-compact")
                    {
                        "arrange-compact"
                    } else {
                        "arrange-menu-Order"
                    };
                    (opener, "menu-")
                }
            };
            let drawing = app.tab.doc.clone();
            let selected = app.tab.selected.clone();
            let revision = app.tab.revision;
            ui.focus(&app, opener);
            let message = ui.activate_focused(&app);
            let _ = app.update(message);
            let foreground = ui.snapshot(&app);
            assert!(!foreground.nodes.is_empty());
            assert!(
                foreground
                    .nodes
                    .iter()
                    .all(|node| node.id.starts_with(prefix))
            );
            assert!(matches!(
                ui.activate(&app, opener),
                operation::Outcome::None
            ));
            ui.tab(&app, false);
            let focused = ui.snapshot(&app);
            assert_eq!(focused.nodes.iter().filter(|node| node.focused).count(), 1);
            assert!(
                focused
                    .nodes
                    .iter()
                    .any(|node| node.focused && node.enabled)
            );
            let (status, messages) = ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
            assert_eq!(status, iced::event::Status::Captured);
            assert_eq!(messages.len(), 1);
            for message in messages {
                let _ = app.update(message);
            }
            ui.assert_focused(&app, opener);
            assert!(app.context_menu.is_none());
            assert!(!app.imports.menu && !app.tab.inspector_ui.menu_open());

            if popup == "import" {
                ui.tab(&app, false);
                ui.assert_focused(&app, "import-choose-file");
            } else if popup == "export" {
                let message = ui.activate_focused(&app);
                let _ = app.update(message);
                ui.tab(&app, false);
                ui.assert_focused(&app, "figure-format-svg");
                let message = ui.activate_focused(&app);
                assert!(matches!(
                    message,
                    Message::InspectorAction(inspector::Action::Figure(
                        inspector::FigureFormat::Svg
                    ))
                ));
                let _ = app.update(message);
                assert!(!app.tab.inspector_ui.menu_open());
                let closed = ui.snapshot(&app);
                let format = closed.nodes.iter().find(|node| node.id == opener).unwrap();
                assert_eq!(format.name, "Figure format: SVG");
                assert_eq!(format.expanded, Some(false));
                ui.assert_focused(&app, opener);
            }
            assert_eq!(app.tab.doc, drawing);
            assert_eq!(app.tab.selected, selected);
            assert_eq!(app.tab.revision, revision);
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in real mechanism attachment native button metadata/action regression"]
async fn mechanism_attachment_92_native_detach_buttons_preserve_curve_and_one_undo() {
    use crate::app::arrows::Action;
    use reshiki::{arrows::Preset, document::Document};
    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    for (id, label, start) in [
        ("arrow.detach-start", "Detach arrow start", true),
        ("arrow.detach-end", "Detach arrow end", false),
    ] {
        ui.cache = Cache::new();
        let (mut app, _) = App::new();
        app.viewport = size;
        app.tab.doc = Document::from_native_file(include_bytes!(
            "../../../tests/fixtures/mechanism-attachments-92/before.rsk"
        ))
        .unwrap();
        app.tab.saved = app.tab.doc.clone();
        let _ = app.update(Message::ArrowStyle(Preset::Curved));
        app.edit(Edit::ArrowTarget(Point::new(0., -29.166668), false));
        app.edit(Edit::ArrowTarget(Point::new(-36.373, -21.), false));
        let before = app.tab.doc.clone();
        let snapshot = ui.snapshot(&app);
        let button = snapshot.nodes.iter().find(|n| n.id == id).expect(id);
        assert_eq!(button.name, label);
        assert_eq!(button.role, Role::Button);
        assert!(button.enabled);
        let operation::Outcome::Some(message) = ui.activate(&app, id) else {
            panic!("native activation {id}")
        };
        assert!(matches!(
            (&message, start),
            (Message::ArrowAction(Action::DetachStart), true)
                | (Message::ArrowAction(Action::DetachEnd), false)
        ));
        let _ = app.update(message);
        let arrow = &app.tab.doc.arrows[0];
        assert_eq!(arrow.cubic, before.arrows[0].cubic);
        assert_eq!(
            (arrow.start, arrow.end),
            (before.arrows[0].start, before.arrows[0].end)
        );
        assert_eq!(arrow.start_anchor.is_none(), start);
        assert_eq!(arrow.end_anchor.is_none(), !start);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc, before);
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test]
async fn flat_studio_action_stays_visible_while_properties_scroll() {
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.resize_inspector(260.);
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(36., -21.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a, b]);

    let edit = "structure-open-studio-3d";
    let tree = ui.snapshot(&app);
    let button = tree.nodes.iter().find(|n| n.id == edit).unwrap();
    let target = button
        .visible_bounds
        .expect("visible without focusing or scrolling");
    assert!(target.height >= button.bounds.height - 0.01);
    assert!(target.width >= button.bounds.width - 0.01);
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "selection-delete" && n.visible_bounds.is_none())
    );
    ui.focus(&app, "selection-delete");
    let scrolled = ui.snapshot(&app);
    let pinned = scrolled.nodes.iter().find(|n| n.id == edit).unwrap();
    assert_eq!(pinned.visible_bounds, Some(target));
    assert!(
        ui.click_at(&app, target.center())
            .iter()
            .any(|message| matches!(
                message,
                Message::Studio3d(crate::app::studio3d::Action::OpenLinkedFromSelection)
            ))
    );
}

#[cfg(not(feature = "desktop-lite"))]
#[tokio::test]
async fn returning_from_studio_keeps_the_same_visible_edit_action() {
    use crate::app::studio3d::Action;
    use reshiki::models3d::Display;
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.resize_inspector(260.);
    let drawing = app.tab.id;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(36., -21.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a, b]);
    let tree = ui.snapshot(&app);
    let edit = tree
        .nodes
        .iter()
        .find(|n| n.id == "structure-open-studio-3d")
        .unwrap();
    let target = edit.visible_bounds.unwrap();
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    for display in [Display::Both, Display::ThreeD] {
        app.tab.doc.models[0].display = display;
        app.set_selection(vec![a, b]);
        let tree = ui.snapshot(&app);
        let button = tree.nodes.iter().find(|n| n.id == edit.id).unwrap();
        assert_eq!(button.visible_bounds, Some(target), "{display:?}");
        assert_eq!(button.name, edit.name);
        let message = ui
            .click_at(&app, target.center())
            .into_iter()
            .find(|m| matches!(m, Message::Studio3d(Action::OpenLinkedFromSelection)))
            .unwrap();
        let _ = app.update(message);
        assert_eq!(app.tab.id, studio);
        assert_eq!(app.strip().count(), 2);
        app.select_tab(app.tab_index(drawing).unwrap());
    }
}

#[tokio::test]
async fn linked_display_buttons_stay_clickable_while_properties_scroll() {
    use reshiki::models3d::Display;
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.appearance.drawing_focus = true;
    app.resize_inspector(260.);
    app.tab.busy = false;
    let (doc, atoms, _) = crate::canvas::tilt::shown(Display::ThreeD);
    app.tab.doc = doc;
    app.set_selection(atoms.to_vec());

    let buttons = |tree: &Snapshot| {
        [
            "structure-show-2D",
            "structure-show-3D",
            "structure-show-Both",
        ]
        .map(|id| {
            let node = tree.nodes.iter().find(|node| node.id == id).unwrap();
            let visible = node
                .visible_bounds
                .unwrap_or_else(|| panic!("{id} is offscreen"));
            assert!(visible.height >= node.bounds.height - 0.01, "{id}");
            assert!(visible.width >= node.bounds.width - 0.01, "{id}");
            node.bounds.center()
        })
    };
    let tree = ui.snapshot(&app);
    let targets = buttons(&tree);
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.id == "selection-delete" && n.visible_bounds.is_none())
    );
    for (target, display) in
        targets
            .into_iter()
            .zip([Display::TwoD, Display::ThreeD, Display::Both])
    {
        ui.focus(&app, "selection-delete");
        assert_eq!(buttons(&ui.snapshot(&app)), targets);
        let message = ui
            .click_at(&app, target)
            .into_iter()
            .find(|m| matches!(m, Message::Models3d(_)))
            .unwrap();
        let task = app.update(message);
        ui.run_task(&mut app, task).await;
        assert_eq!(app.tab.doc.models[0].display, display);
    }
    assert_eq!(buttons(&ui.snapshot(&app)), targets);
}

#[tokio::test]
async fn linked_display_buttons_respect_stale_layouts_and_busy_drawings() {
    use reshiki::models3d::{Display, Layout};
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.tab.busy = false;
    let (mut doc, atoms, _) = crate::canvas::tilt::shown(Display::ThreeD);
    doc.models[0].layout = Layout::View;
    doc.atom_mut(atoms[0]).unwrap().element = "N".into();
    app.tab.doc = doc;
    app.set_selection(atoms.to_vec());
    assert!(app.model_stale(0));

    let enabled = |tree: &Snapshot| {
        [
            "structure-show-2D",
            "structure-show-3D",
            "structure-show-Both",
        ]
        .map(|id| {
            tree.nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap()
                .enabled
        })
    };
    assert_eq!(enabled(&ui.snapshot(&app)), [false, true, true]);
    assert!(matches!(
        ui.activate(&app, "structure-show-2D"),
        operation::Outcome::None
    ));
    app.tab.doc.models[0].layout = Layout::Original;
    assert_eq!(enabled(&ui.snapshot(&app)), [true; 3]);
    app.tab.busy = true;
    assert_eq!(enabled(&ui.snapshot(&app)), [false; 3]);
}

#[tokio::test]
async fn structure_display_switch_keeps_focus_through_history() {
    use reshiki::models3d::Display;
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.tab.busy = false;
    app.resize_inspector(260.);
    let (doc, atoms, _) = crate::canvas::tilt::shown(Display::Both);
    app.tab.doc = doc;
    app.set_selection(atoms.to_vec());
    for (label, display) in [
        ("3D", Display::ThreeD),
        ("2D", Display::TwoD),
        ("3D", Display::ThreeD),
        ("Both", Display::Both),
    ] {
        let id = format!("structure-show-{label}");
        ui.focus(&app, &id);
        let previous = app.tab.doc.models[0].display;
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        assert_eq!(app.tab.doc.models[0].display, display);
        ui.assert_focused(&app, &id);
        ui.undo(&mut app);
        assert_eq!(app.tab.doc.models[0].display, previous);
        ui.assert_focused(&app, &id);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc.models[0].display, display);
        ui.assert_focused(&app, &id);
        let edit = "structure-open-studio-3d";
        ui.focus(&app, edit);
        ui.undo(&mut app);
        ui.assert_focused(&app, edit);
        let _ = app.update(Message::Redo);
        ui.assert_focused(&app, edit);
    }
}

#[tokio::test]
async fn structure_display_switch_follows_the_control_between_pages() {
    use reshiki::models3d::Display;
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.tab.busy = false;
    let (doc, [a, _], _) = crate::canvas::tilt::shown(Display::Both);
    app.tab.doc = doc;
    assert!(app.select_model_view(a));
    for (id, display) in [
        ("structure-show-3D", Display::ThreeD),
        ("structure-show-2D", Display::TwoD),
        ("structure-show-Both", Display::Both),
    ] {
        if display == Display::TwoD {
            app.tab.inspector_ui.model_controls = true;
        }
        if display == Display::Both {
            app.tab.inspector_ui.model_controls = false;
            app.tab.doc = reshiki::crystal::read(
                "cif",
                include_str!("../../../tests/fixtures/crystal/nacl.cif"),
            )
            .unwrap()
            .0;
            app.tab.doc.models[0].display = Display::TwoD;
            app.set_selection(vec![app.tab.doc.atoms[0].id]);
        }
        ui.focus(&app, id);
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        assert_eq!(app.tab.doc.models[0].display, display, "{id}");
        ui.assert_focused(&app, id);
    }
}

#[tokio::test]
#[ignore = "Opt-in real Structure inspector and linked Studio keyboard regression"]
async fn studio_controls_edit_a_flat_molecule_and_reopen_its_hidden_model_by_keyboard() {
    use crate::app::studio3d::Action;
    use reshiki::models3d::{Display, Style};

    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    let _ = app.update(Message::WindowSize(size));
    app.inspector_open = true;
    app.resize_inspector(260.);
    let drawing = app.tab.id;
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(36., -21.));
    let c = doc.add_atom("O", Point::new(72., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    app.set_selection(vec![a, b, c]);

    let edit = "structure-open-studio-3d";
    app.tab.busy = true;
    let tree = ui.snapshot(&app);
    assert!(tree.nodes.iter().any(|n| n.id == edit && !n.enabled));
    assert!(matches!(ui.activate(&app, edit), operation::Outcome::None));
    app.tab.busy = false;
    for hidden in [false, true] {
        let tree = ui.snapshot(&app);
        let button = tree.nodes.iter().find(|n| n.id == edit).unwrap();
        assert_eq!(button.name, "Edit in 3D");
        assert_eq!(button.role, Role::Button);
        assert!(button.enabled);
        ui.focus(&app, "inspector-tab-Export");
        ui.tab(&app, false);
        ui.assert_focused(&app, edit);
        let open = ui.activate_focused(&app);
        assert!(matches!(
            open,
            Message::Studio3d(Action::OpenLinkedFromSelection)
        ));
        let _ = app.update(open);
        assert!(app.active_is_studio3d(), "{}", app.status);
        if hidden {
            ui.focus(&app, "studio3d-style-Stick");
            let _ = app.update(ui.activate_focused(&app));
        }
        ui.focus(&app, "studio3d-update-2d-model");
        let _ = app.update(ui.activate_focused(&app));
        assert_eq!(app.tab.id, drawing, "{}", app.status);
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(app.tab.doc.atoms.len(), 3);
        let model = &app.tab.doc.models[0];
        assert_eq!(model.linked_ids(&app.tab.doc), [a, b, c]);
        if hidden {
            assert_eq!(model.style, Style::Stick);
            assert_eq!(model.display, Display::TwoD);
        } else {
            assert_eq!(model.display, Display::Both);
            let tree = ui.snapshot(&app);
            assert!(tree.nodes.iter().any(|n| n.id == edit && n.enabled));
            ui.focus(&app, "structure-show-2D");
            let _ = app.update(ui.activate_focused(&app));
            assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
        }
    }

    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        Point::new(100., 100.),
        Point::new(160., 100.),
        Default::default(),
        Default::default(),
    ));
    app.set_selection(vec![a, b, c, arrow]);
    let mixed = ui.snapshot(&app);
    assert!(mixed.nodes.iter().any(|n| n.id == "structure-show-2D"));
    assert!(!mixed.nodes.iter().any(|n| n.id == edit));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn studio_neb_endpoint_controls_stay_with_their_tab() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    const CLEAR: &str = "studio3d-neb-clear";
    const IMAGES: &str = "studio3d-neb-images";

    let size = Size::new(1280., 1080.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |ui: &mut Ui, app: &mut App, images: &str| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Ethanol),
            Action::SelectPage(InspectorPage::Compute),
        ] {
            let _ = app.studio3d_action(action);
        }
        let operation::Outcome::Some(neb) = ui.activate(app, "studio3d-option-SetComputeTask(Neb)")
        else {
            panic!("missing NEB task");
        };
        let _ = app.update(neb);
        for action in [
            Action::SetNebReactant,
            Action::SelectAtomFromList(2),
            Action::NudgeSelected([0., 0.4, 0.]),
            Action::SetNebProduct,
            Action::SetNebImages(images.into()),
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    };
    let source = open(&mut ui, &mut app, "5");
    let target = open(&mut ui, &mut app, "9");
    app.select_tab(app.tab_index(source).unwrap());
    let pair = |app: &App| app.tab.studio3d.as_ref().unwrap().has_neb_endpoints();
    let images = |ui: &mut Ui, app: &App| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == IMAGES)
            .unwrap()
            .value
            .unwrap()
    };
    let operation::Outcome::Some(stale) = ui.activate(&app, CLEAR) else {
        panic!("missing Clear endpoints");
    };
    for id in [CLEAR, IMAGES] {
        ui.focus(&app, id);
        let event = if id == CLEAR {
            key(Named::Enter, Modifiers::empty(), false)
        } else {
            assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
            character("7", Code::Digit7, Modifiers::empty())
        };
        // Both events see the old widgets. The tab switch dispatches first.
        let mut tree = UserInterface::build(
            app.view(),
            size,
            std::mem::take(&mut ui.cache),
            &mut ui.renderer,
        );
        let mut messages = Vec::new();
        let _ = tree.update(
            &[key(Named::Tab, Modifiers::CTRL, false), event],
            mouse::Cursor::Unavailable,
            &mut ui.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        ui.cache = tree.into_cache();
        assert!(matches!(
            messages.as_slice(),
            [Message::Tabs(_), Message::Studio3d(_)]
        ));
        for msg in messages {
            let task = app.update(msg);
            ui.run_task(&mut app, task).await;
        }
        assert_eq!(app.tab.id, target);
        assert!(
            pair(&app),
            "the old Clear key erased the other tab’s endpoints"
        );
        assert_eq!(images(&mut ui, &app), "9");
        assert!(
            !ui.snapshot(&app)
                .nodes
                .iter()
                .any(|n| n.id == id && n.focused)
        );
        app.select_tab(app.tab_index(source).unwrap());
        assert!(pair(&app));
        assert_eq!(images(&mut ui, &app), "5");
    }

    // An activation from a previous visit is stale even back on the original tab.
    let _ = app.update(stale);
    assert!(pair(&app));
    ui.focus(&app, IMAGES);
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    for msg in ui
        .event(&app, character("7", Code::Digit7, Modifiers::empty()))
        .1
    {
        let _ = app.update(msg);
    }
    assert_eq!(images(&mut ui, &app), "7");
    ui.focus(&app, CLEAR);
    let _ = app.update(ui.activate_focused(&app));
    assert!(!pair(&app));
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "Opt-in retained NEB controls, IDPP and local band calculation"]
async fn studio_neb_result_buttons_navigate_apply_and_revert_the_visible_image() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};

    let size = Size::new(1024., 640.);
    let mut ui =
        Ui::with_backend(size, std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref()).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Compute),
    ] {
        let _ = app.studio3d_action(action);
    }
    let native = |ui: &mut Ui, app: &App, id: &str| {
        let operation::Outcome::Some(message) = ui.activate(app, id) else {
            panic!("missing native action for {id}")
        };
        message
    };
    let document = |app: &App| {
        app.tab
            .studio3d
            .as_ref()
            .unwrap()
            .to_recovery_json()
            .unwrap()
    };
    let _ = app.update(native(&mut ui, &app, "studio3d-option-SetComputeTask(Neb)"));
    let _ = app.update(native(&mut ui, &app, "studio3d-neb-reactant"));
    for action in [
        Action::SelectAtomFromList(2),
        Action::NudgeSelected([0., 0.4, 0.]),
        Action::SetNebImages("5".into()),
    ] {
        let _ = app.studio3d_action(action);
    }
    let _ = app.update(native(&mut ui, &app, "studio3d-neb-product"));
    let original = document(&app);
    let task = app.update(native(&mut ui, &app, "studio3d-neb-preview"));
    ui.run_task(&mut app, task).await;
    fn result(ui: &mut Ui, app: &App, key: &str) -> reshiki::accessibility::Node {
        let prefix = format!("studio3d-result-{key}-");
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|node| node.id.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing result control {key}"))
    }
    async fn walk_images(ui: &mut Ui, app: &mut App, next_id: &str) {
        let _ = app.studio3d_action(Action::ScrubTrajectory(0));
        ui.focus(app, next_id);
        let first = result(ui, app, "next");
        assert_eq!(first.value.as_deref(), Some("Image 1 of 5"));
        // Keep the pointer still. Refocusing Next at each step would mask a layout shift.
        let point = first.visible_bounds.unwrap().center();
        for image in 2..=5 {
            for message in ui.click_at(app, point) {
                let task = app.update(message);
                ui.run_task(app, task).await;
            }
            let next = result(ui, app, "next");
            assert_eq!(next.value, Some(format!("Image {image} of 5")));
            assert_eq!(next.enabled, image < 5);
            let center = next.visible_bounds.unwrap().center();
            assert!(
                center.distance(point) < 0.5,
                "Image {image}: Next moved from {point:?} to {center:?}"
            );
        }
    }
    let previous = result(&mut ui, &app, "previous");
    let next = result(&mut ui, &app, "next");
    let apply = result(&mut ui, &app, "apply");
    let jump = result(&mut ui, &app, "jump");
    let assert_revealed = |control: &reshiki::accessibility::Node| {
        assert!(
            control.visible_bounds.is_some_and(|rect| {
                rect.height >= control.bounds.height - 0.01
                    && rect.width >= control.bounds.width - 0.01
            }),
            "{} should be visible when the path is ready",
            control.name
        );
    };
    for control in [&previous, &next, &apply, &jump] {
        assert_revealed(control);
    }
    assert_eq!(previous.name, "Previous image");
    assert_eq!(next.name, "Next image");
    assert_eq!(apply.name, "Apply image");
    assert_eq!(jump.name, "Midpoint");
    assert_eq!(next.value.as_deref(), Some("Image 3 of 5"));
    assert!(!result(&mut ui, &app, "forces").enabled);
    ui.focus(&app, &previous.id);
    ui.tab(&app, false);
    ui.assert_focused(&app, &next.id);
    for image in [4, 5] {
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        assert_eq!(
            result(&mut ui, &app, "apply").value,
            Some(format!("Image {image} of 5"))
        );
    }
    ui.assert_focused(&app, &previous.id);
    assert!(matches!(
        ui.activate(&app, &next.id),
        operation::Outcome::None
    ));
    let _ = app.update(native(&mut ui, &app, &previous.id));
    assert_eq!(
        result(&mut ui, &app, "previous").value.as_deref(),
        Some("Image 4 of 5")
    );
    let _ = app.update(native(&mut ui, &app, &jump.id));
    assert_eq!(result(&mut ui, &app, "apply").value, next.value);
    assert_eq!(document(&app), original);

    // Enter from a previous visit cannot apply a frame after a tab switch.
    let source = app.tab.id;
    ui.focus(&app, &apply.id);
    let stale = ui.activate_focused(&app);
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.select_tab(app.tab_index(source).unwrap());
    let _ = app.update(stale);
    assert_eq!(document(&app), original);

    ui.focus(&app, &apply.id);
    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    assert_ne!(document(&app), original);
    assert!(matches!(
        ui.activate(&app, &apply.id),
        operation::Outcome::None
    ));
    let revert = result(&mut ui, &app, "revert");
    assert_eq!(revert.name, "Revert applied image");
    ui.assert_focused(&app, &revert.id);
    let task = app.update(native(&mut ui, &app, &revert.id));
    ui.run_task(&mut app, task).await;
    ui.assert_focused(&app, &apply.id);
    assert_eq!(document(&app), original);
    assert!(matches!(
        ui.activate(&app, &previous.id),
        operation::Outcome::None
    ));
    assert!(matches!(
        ui.activate(&app, &revert.id),
        operation::Outcome::None
    ));

    walk_images(&mut ui, &mut app, &next.id).await;
    assert_eq!(document(&app), original);

    // A calculated band marks the selected image even if there is no peak.
    let task = app.studio3d_action(Action::RunLocalPreview);
    ui.run_task(&mut app, task).await;
    let ts = result(&mut ui, &app, "jump");
    assert_revealed(&ts);
    assert!(ts.name == "Jump to TS candidate" || ts.name == "Jump to marked image");
    let current = result(&mut ui, &app, "apply").value;
    assert_eq!(current, Some(format!("{} of 5", ts.value.unwrap())));
    walk_images(&mut ui, &mut app, &next.id).await;
    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    let _ = app.update(native(&mut ui, &app, &ts.id));
    assert_eq!(result(&mut ui, &app, "apply").value, current);
    assert_eq!(document(&app), original);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "Opt-in Studio worker command focus and keyboard regression"]
async fn studio_worker_setup_reveals_command_and_keeps_edit_keys_in_the_field() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Compute),
        Action::ToggleMlipModels,
    ] {
        let _ = app.studio3d_action(action);
    }
    let setup = "studio3d-worker-setup-uma-s-1p1";
    let field = "studio3d-worker-command";
    let before = app.tab.studio3d.as_ref().unwrap().accessibility_context();
    // A developer machine may already have the preset executable on PATH.
    if !ui.snapshot(&app).nodes.iter().any(|n| n.id == setup) {
        ui.focus(&app, "studio3d-model-uma-s-1p1");
        let _ = app.update(ui.activate_focused(&app));
        let _ = app.studio3d_action(Action::SetWorkerCmd("missing-worker-for-test".into()));
        let _ = app.studio3d_action(Action::ToggleMlipModels);
    }

    for (keyboard, batch) in [(false, false), (true, false), (false, true), (true, true)] {
        if keyboard || batch {
            let _ = app.studio3d_action(Action::SetWorkerCmd("missing-worker-for-test".into()));
            let _ = app.studio3d_action(Action::ToggleMlipModels);
        }
        let message = if batch {
            // No app updates between activation, Enter, Select All and Delete.
            // Both the ordered shortcut queue and the ignored-key subscription
            // must leave the molecule alone until the editor appears.
            ui.focus(&app, setup);
            let point = ui
                .snapshot(&app)
                .nodes
                .into_iter()
                .find(|n| n.id == setup)
                .unwrap()
                .visible_bounds
                .unwrap()
                .center();
            let mut tree = UserInterface::build(
                app.view(),
                size,
                std::mem::take(&mut ui.cache),
                &mut ui.renderer,
            );
            let enter = key(Named::Enter, Modifiers::empty(), false);
            let mut events = if keyboard {
                vec![
                    enter.clone(),
                    release(Key::Named(Named::Enter), Code::Enter, Modifiers::empty()),
                ]
            } else {
                tree.operate(&ui.renderer, &mut operation::focusable::unfocus());
                vec![
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                ]
            };
            events.extend([
                enter,
                Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
                character("a", Code::KeyA, Modifiers::COMMAND),
                Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty())),
                key(Named::Delete, Modifiers::empty(), false),
            ]);
            let mut messages = Vec::new();
            let (_, statuses) = tree.update(
                &events,
                mouse::Cursor::Available(point),
                &mut ui.renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            ui.cache = tree.into_cache();
            for (event, status) in events.iter().zip(statuses) {
                if matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { .. })) {
                    assert_eq!(status, iced::event::Status::Captured, "{event:?}");
                }
            }
            assert!(
                matches!(messages.as_slice(), [Message::Studio3d(Action::MlipInput(_, _, input))]
                if matches!(input.as_ref(), Action::SetupMlipWorker(_)))
            );
            messages.pop().unwrap()
        } else if keyboard {
            ui.focus(&app, setup);
            ui.activate_focused(&app)
        } else {
            ui.click(&app, setup).pop().unwrap()
        };
        let task = app.update(message);
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, field);
        if batch {
            let snapshot = ui.snapshot(&app);
            let command = snapshot.nodes.iter().find(|n| n.id == field).unwrap();
            assert_eq!(command.value.as_deref(), Some("missing-worker-for-test"));
        }
        let (status, messages) = ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
        assert_eq!(status, iced::event::Status::Captured);
        assert!(matches!(
            messages.as_slice(),
            [Message::Studio3d(Action::MlipInput(_, _, input))] if matches!(input.as_ref(), Action::TestMlipWorker)
        ));
        let _ = ui.event(
            &app,
            release(Key::Named(Named::Enter), Code::Enter, Modifiers::empty()),
        );
        for message in messages {
            let task = app.update(message);
            ui.run_task(&mut app, task).await;
        }
        ui.assert_focused(&app, field);
        let (status, messages) = ui.command(&app, "a", Code::KeyA);
        assert_eq!(status, iced::event::Status::Captured);
        assert!(messages.is_empty());
        let (status, messages) = ui.event(&app, key(Named::Delete, Modifiers::empty(), false));
        assert_eq!(status, iced::event::Status::Captured);
        assert!(matches!(
            messages.as_slice(),
            [Message::Studio3d(Action::MlipInput(_, _, input))] if matches!(input.as_ref(), Action::SetWorkerCmd(cmd) if cmd.is_empty())
        ));
        for message in messages {
            let _ = app.update(message);
        }
        ui.assert_focused(&app, field);
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().accessibility_context(),
            before
        );
    }
}

#[tokio::test]
async fn studio_filtered_atom_pages_keep_their_indices_and_tab() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = Size::new(1280., 960.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::NaCl),
            Action::SetRepeat(0, 4),
            Action::SetRepeat(1, 4),
            Action::SetRepeat(2, 2),
            Action::BakeSupercell,
            Action::SelectPage(InspectorPage::Build),
            Action::SetAtomFilter("cL".into()),
            Action::SelectAllAtoms,
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    };
    let first = open(&mut app);
    let second = open(&mut app);
    let picks = |app: &App| app.tab.studio3d.as_ref().unwrap().accessibility_context().1;
    ui.focus(&app, "studio3d-atoms-next");
    let _ = app.update(ui.activate_focused(&app));
    let snapshot = ui.snapshot(&app);
    let rows: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|n| n.id.starts_with("studio3d-atom-"))
        .collect();
    assert_eq!(rows.len(), 28);
    assert!(rows.iter().all(|n| n.checked == Some(true)));
    let id = &rows[0].id;
    let index = id
        .strip_prefix("studio3d-atom-")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    ui.focus(&app, id);
    let queued = ui.activate_focused(&app);
    app.select_tab(app.tab_index(first).unwrap());
    let _ = app.update(queued.clone());
    assert_eq!(picks(&app).len(), 256);
    app.select_tab(app.tab_index(second).unwrap());
    let _ = app.update(queued);
    assert_eq!(picks(&app).len(), 256);
    ui.focus(&app, id);
    let _ = app.update(ui.activate_focused(&app));
    assert_eq!(picks(&app), [index]);
}

#[tokio::test]
async fn studio_lattice_ownership_tiny_skia() {
    studio_lattice_ownership("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Requires a wgpu adapter"]
async fn studio_lattice_ownership_wgpu() {
    studio_lattice_ownership("wgpu").await;
}

async fn studio_lattice_ownership(backend: &str) {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = Size::new(1280., 1100.);
    let mut ui = Ui::with_backend(size, Some(backend)).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Silicon),
            Action::SelectPage(InspectorPage::Cell),
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    };
    let first = open(&mut app);
    let second = open(&mut app);
    let bake = "studio3d-action-Bake supercell";
    let context = |app: &App| app.tab.studio3d.as_ref().unwrap().accessibility_context();
    for id in [
        bake,
        "studio3d-field-a (Å)",
        "studio3d-action-Apply cell",
        "studio3d-cell-reduce",
    ] {
        app.select_tab(app.tab_index(first).unwrap());
        ui.focus(&app, id);
        let queued = (id == bake).then(|| ui.activate_focused(&app));
        app.select_tab(app.tab_index(second).unwrap());
        let leaked = ui
            .snapshot(&app)
            .nodes
            .iter()
            .any(|node| node.id == id && node.focused);
        if let Some(message) = queued {
            let before = context(&app);
            let _ = app.update(message);
            assert_eq!(context(&app), before, "supercell applied to the wrong tab");
        }
        assert!(!leaked, "focus leaked across tabs for {id}");
    }
    let before = context(&app);
    ui.focus(&app, bake);
    let _ = app.update(ui.activate_focused(&app));
    assert_ne!(context(&app), before);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn studio_ssh_controls_discard_focus_and_delayed_activation_on_tab_switch() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Benzene),
            Action::SelectPage(InspectorPage::Input),
            Action::SetHpcHost("cluster.invalid".into()),
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    };
    let first = open(&mut app);
    let second = open(&mut app);
    for id in [
        "studio3d-action-Submit via SSH",
        "studio3d-action-Poll queue",
    ] {
        app.select_tab(app.tab_index(first).unwrap());
        ui.focus(&app, id);
        let stale = ui.activate_focused(&app);
        app.select_tab(app.tab_index(second).unwrap());
        assert!(
            !ui.snapshot(&app)
                .nodes
                .iter()
                .any(|node| node.id == id && node.focused),
            "focus leaked across tabs for {id}"
        );
        let (_, messages) = ui.event(&app, key(Named::Enter, Modifiers::empty(), false));
        assert!(
            matches!(messages.as_slice(), [Message::ContextKey(key)] if key == "Enter"),
            "Enter must reach the workspace after switching tabs away from {id}"
        );
        // Never run the SSH future. Count only tasks queued by each action.
        assert_eq!(app.update(stale).units(), 0, "late activation of {id}");
        ui.focus(&app, id);
        assert_eq!(app.update(ui.activate_focused(&app)).units(), 1);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "Opt-in retained Studio worker focus and tab ownership regression"]
async fn studio_worker_tab_return_and_same_batch_input_stay_with_their_owner() {
    use crate::app::studio3d::{Action, InspectorPage, Preset, WORKER_COMMAND_ID};
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let setup = "studio3d-worker-setup-custom-jsonl-stdio";
    let previous = key(Named::Tab, Modifiers::CTRL | Modifiers::SHIFT, false);
    let next = key(Named::Tab, Modifiers::CTRL, false);
    let open_picker = |app: &mut App| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Benzene),
            Action::SelectPage(InspectorPage::Compute),
            Action::ToggleMlipModels,
        ] {
            let _ = app.studio3d_action(action);
        }
    };
    open_picker(&mut app);
    let first = app.tab.id;
    let before = app.tab.studio3d.as_ref().unwrap().accessibility_context();
    ui.focus(&app, setup);
    for msg in ui
        .event(&app, key(Named::Escape, Modifiers::empty(), false))
        .1
    {
        let task = app.update(msg);
        ui.run_task(&mut app, task).await;
    }
    ui.assert_focused(&app, "studio3d-model-picker");
    let _ = app.update(ui.activate_focused(&app));
    ui.focus(&app, setup);
    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    let operation::Outcome::Some(edit) = ui.set_value(&app, WORKER_COMMAND_ID, "first") else {
        panic!("expected a live worker edit");
    };
    assert!(
        matches!(&edit, Message::Studio3d(Action::MlipInput(_, _, inner)) if matches!(&**inner, Action::SetWorkerCmd(value) if value == "first"))
    );
    let _ = app.update(edit);
    assert_eq!(
        ui.snapshot(&app)
            .nodes
            .iter()
            .find(|n| n.id == WORKER_COMMAND_ID)
            .unwrap()
            .value
            .as_deref(),
        Some("first")
    );
    ui.assert_focused(&app, WORKER_COMMAND_ID);

    open_picker(&mut app);
    ui.focus(&app, "studio3d-model-local-preview-lj");
    let _ = app.update(ui.activate_focused(&app));
    assert!(
        !ui.snapshot(&app)
            .nodes
            .iter()
            .any(|n| n.id == WORKER_COMMAND_ID)
    );
    for msg in ui.event(&app, previous.clone()).1 {
        let task = app.update(msg);
        ui.run_task(&mut app, task).await;
    }
    assert_eq!(app.tab.id, first);
    ui.assert_focused(&app, WORKER_COMMAND_ID);
    for msg in ui
        .event(&app, key(Named::Enter, Modifiers::empty(), false))
        .1
    {
        let _ = app.update(msg);
    }
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    for msg in ui
        .event(&app, key(Named::Delete, Modifiers::empty(), false))
        .1
    {
        let _ = app.update(msg);
    }
    let command = |ui: &mut Ui, app: &App| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == WORKER_COMMAND_ID)
            .unwrap()
            .value
            .unwrap()
    };
    assert_eq!(command(&mut ui, &app), "");
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().accessibility_context(),
        before
    );
    let _ = app.studio3d_action(Action::SetWorkerCmd("first".into()));
    for msg in ui.event(&app, next.clone()).1 {
        let _ = app.update(msg);
    }
    let _ = app.studio3d_action(Action::ToggleMlipModels);
    ui.focus(&app, setup);
    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    let _ = app.studio3d_action(Action::SetWorkerCmd("second".into()));
    ui.focus(&app, WORKER_COMMAND_ID);

    // Iced processes both events on the old tree before draining messages.
    let mut tree = UserInterface::build(
        app.view(),
        size,
        std::mem::take(&mut ui.cache),
        &mut ui.renderer,
    );
    let mut messages = Vec::new();
    let _ = tree.update(
        &[
            previous.clone(),
            character("x", Code::KeyX, Modifiers::empty()),
        ],
        mouse::Cursor::Unavailable,
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    ui.cache = tree.into_cache();
    assert!(
        matches!(&*messages, [Message::Tabs(_), Message::Studio3d(Action::MlipInput(_, _, input))]
        if matches!(input.as_ref(), Action::SetWorkerCmd(value) if value == "secondx"))
    );
    for msg in messages {
        let task = app.update(msg);
        ui.run_task(&mut app, task).await;
    }
    assert_eq!(app.tab.id, first);
    ui.assert_focused(&app, WORKER_COMMAND_ID);
    assert_eq!(command(&mut ui, &app), "first");
    for msg in ui.click(&app, "studio3d-worker-check") {
        let _ = app.update(msg);
    }
    for event in [next, previous] {
        for msg in ui.event(&app, event).1 {
            let task = app.update(msg);
            ui.run_task(&mut app, task).await;
        }
        if app.tab.id != first {
            assert_eq!(command(&mut ui, &app), "second");
            ui.assert_focused(&app, WORKER_COMMAND_ID);
        }
    }
    assert_eq!(app.tab.id, first);
    assert!(matches!(
        &*ui.command(&app, "a", Code::KeyA).1,
        [Message::SelectAll]
    ));
}

#[tokio::test]
async fn studio_particle_native_set_value_edits_only_the_current_visit() {
    use crate::app::studio3d::{Action, InspectorPage};

    let size = Size::new(1280., 900.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        for action in [
            Action::OpenNewTab,
            Action::SelectPage(InspectorPage::Cell),
            Action::ToggleSection("Nanoparticles"),
        ] {
            let _ = app.update(Message::Studio3d(action));
        }
        app.tab.id
    };
    let value = |ui: &mut Ui, app: &App, id: &str| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap()
            .value
            .unwrap()
    };
    let source = open(&mut app);
    for (field, edit) in [
        ("element", "Au"),
        ("spacing", "2.91"), // Different from the Au example filled by the preceding edit.
        ("radius", "7"),
        ("shells", "2"),
    ] {
        if field == "shells" {
            ui.focus(&app, "studio3d-particle-Icosahedron");
            let _ = app.update(ui.activate_focused(&app));
        }
        let id = format!("studio3d-particle-{field}");
        let snapshot = ui.snapshot(&app);
        let tree = app
            .accessibility
            .tree
            .update(&snapshot, "ReShiki", Rectangle::with_size(size), 1.)
            .unwrap();
        let (target, node) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some(id.as_str()))
            .unwrap();
        assert!(node.supports_action(accesskit::Action::SetValue));
        assert_ne!(node.value(), Some(edit));
        let request = accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: *target,
            data: Some(accesskit::ActionData::Value(edit.into())),
        };
        let task = app.update(Message::Accessibility(super::Action::Native(
            app.accessibility.generation,
            app.accessibility.context_version,
            request,
        )));
        ui.run_task(&mut app, task).await;
        assert_eq!(value(&mut ui, &app, &id), edit, "{id}");
    }

    // Delay an already resolved edit past a tab switch, even past a return
    // to the same tab. The inner action must retain the original visit.
    let element = "studio3d-particle-element";
    let operation::Outcome::Some(stale) = ui.set_value(&app, element, "Ag") else {
        panic!("expected a live particle edit");
    };
    assert_ne!(open(&mut app), source);
    let _ = app.update(stale.clone());
    assert_eq!(value(&mut ui, &app, element), "Pt");
    app.select_tab(app.tab_index(source).unwrap());
    let _ = app.update(stale);
    assert_eq!(value(&mut ui, &app, element), "Au");
}

#[tokio::test]
async fn studio_particle_tab_ownership_tiny_skia() {
    studio_particle_tab_ownership("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Requires a wgpu adapter"]
async fn studio_particle_tab_ownership_wgpu() {
    studio_particle_tab_ownership("wgpu").await;
}

async fn studio_particle_tab_ownership(backend: &str) {
    use crate::app::studio3d::{Action, InspectorPage};

    let size = Size::new(1280., 900.);
    let mut ui = Ui::with_backend(size, Some(backend)).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Cell));
        app.tab.id
    };
    let source = open(&mut app);
    let _ = app.studio3d_action(Action::ToggleSection("Nanoparticles"));
    let target = open(&mut app);
    let count = app.strip().count();
    app.select_tab(app.tab_index(source).unwrap());
    let next = key(Named::Tab, Modifiers::CTRL, false);
    let previous = key(Named::Tab, Modifiers::CTRL | Modifiers::SHIFT, false);
    let choose = |ui: &mut Ui, app: &mut App, id: &str| {
        ui.focus(app, id);
        let _ = app.update(ui.activate_focused(app));
    };
    choose(&mut ui, &mut app, "studio3d-particle-preset-Au");
    let ico = "studio3d-particle-Icosahedron";
    let mut collapsed = true;
    for (suffix, expected) in [
        ("create", None),
        ("element", Some("Pt")),
        ("spacing", Some("2.775")),
        ("radius", Some("6")),
        ("shells", Some("1")),
        ("create", None),
    ] {
        let id = format!("studio3d-particle-{suffix}");
        ui.focus(&app, &id);
        let event = if expected.is_some() {
            assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
            character("9", Code::Digit9, Modifiers::empty())
        } else {
            key(Named::Enter, Modifiers::empty(), false)
        };

        // Both events reach the source tree before the application sees Tab.
        let mut tree = UserInterface::build(
            app.view(),
            size,
            std::mem::take(&mut ui.cache),
            &mut ui.renderer,
        );
        let mut messages = Vec::new();
        let _ = tree.update(
            &[next.clone(), event],
            mouse::Cursor::Unavailable,
            &mut ui.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        ui.cache = tree.into_cache();
        assert!(matches!(
            messages.as_slice(),
            [Message::Tabs(_), Message::Studio3d(Action::CellInput(..))]
        ));
        for msg in messages {
            let task = app.update(msg);
            ui.run_task(&mut app, task).await;
        }
        assert_eq!(app.tab.id, target);
        assert_eq!(app.strip().count(), count);
        if suffix == "element" {
            // Even a collapsed destination must not accept a queued edit.
            let _ = app.studio3d_action(Action::ToggleSection("Nanoparticles"));
            collapsed = false;
        }
        let node = ui.snapshot(&app).nodes.into_iter().find(|n| n.id == id);
        if collapsed {
            assert!(node.is_none());
        } else {
            let node = node.unwrap();
            assert!(!node.focused, "{id}");
            assert_eq!(node.value.as_deref(), expected, "{id}");
        }
        if suffix == "radius" {
            choose(&mut ui, &mut app, ico);
        }
        for msg in ui.event(&app, previous.clone()).1 {
            let task = app.update(msg);
            ui.run_task(&mut app, task).await;
        }
        assert_eq!(app.tab.id, source);
        if suffix == "radius" {
            choose(&mut ui, &mut app, ico);
        }
    }

    // Separate updates: a selected Au value must not become a selected Pt value.
    let element = "studio3d-particle-element";
    ui.focus(&app, element);
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    for msg in ui.event(&app, next).1 {
        let task = app.update(msg);
        ui.run_task(&mut app, task).await;
    }
    assert_eq!(app.tab.id, target);
    for msg in ui
        .event(&app, character("c", Code::KeyC, Modifiers::empty()))
        .1
    {
        let _ = app.update(msg);
    }
    let value = |ui: &mut Ui, app: &App| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == element)
            .unwrap()
            .value
            .unwrap()
    };
    assert_eq!(value(&mut ui, &app), "Pt");
    ui.focus(&app, element);
    assert!(ui.command(&app, "a", Code::KeyA).1.is_empty());
    for msg in ui
        .event(&app, character("C", Code::KeyC, Modifiers::empty()))
        .1
    {
        let _ = app.update(msg);
    }
    assert_eq!(value(&mut ui, &app), "C");
    choose(&mut ui, &mut app, "studio3d-particle-create");
    assert_eq!(app.strip().count(), count + 1);
}

#[tokio::test]
async fn studio_periodic_table_focus_tiny_skia() {
    studio_periodic_table_focus("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Requires a wgpu adapter"]
async fn studio_periodic_table_focus_wgpu() {
    studio_periodic_table_focus("wgpu").await;
}

async fn studio_periodic_table_focus(backend: &str) {
    use crate::app::studio3d::{Action, InspectorPage};

    let size = Size::new(1280., 820.);
    let mut ui = Ui::with_backend(size, Some(backend)).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));

    // The rail picker moves focus to the first placement on an empty canvas.
    ui.focus(&app, "studio3d-periodic-table");
    for target in ["studio3d-element-C", "studio3d-place-origin"] {
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, target);
    }

    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    assert!(app.tab.studio3d.as_ref().unwrap().has_atoms());

    for opener in ["studio3d-periodic-table", "studio3d-build-table"] {
        let _ = app.studio3d_action(Action::SetActiveElement("C".into()));
        ui.focus(&app, opener);
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, "studio3d-element-C");
        ui.tab(&app, false);
        ui.assert_focused(&app, "studio3d-element-N");
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, opener);

        // Enter on the restored opener reopens directly at the new selection.
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, "studio3d-element-N");
        let (_, messages) = ui.event(&app, key(Named::Escape, Modifiers::empty(), false));
        assert!(matches!(messages.as_slice(), [Message::Escape]));
        for message in messages {
            let task = app.update(message);
            ui.run_task(&mut app, task).await;
        }
        ui.assert_focused(&app, opener);

        // Choosing a non-rail element inserts a new row above the rail opener.
        for (id, target) in [
            (opener, "studio3d-element-N"),
            ("studio3d-element-W", opener),
            (opener, "studio3d-element-W"),
            ("studio3d-close-table", opener),
        ] {
            let messages = ui.click(&app, id);
            assert_eq!(messages.len(), 1);
            for message in messages {
                let task = app.update(message);
                ui.run_task(&mut app, task).await;
            }
            ui.assert_focused(&app, target);
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in Studio ligand picking through native controls"]
async fn studio_buried_ligand_picker_keeps_focus_and_exits_without_clearing_the_center() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = Size::new(990., 708.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ferrocene),
        Action::SelectPage(InspectorPage::Analyze),
        Action::SelectAtomFromList(0),
    ] {
        let _ = app.studio3d_action(action);
    }
    let node = |ui: &mut Ui, app: &App, id: &str| {
        let tree = ui.snapshot(app);
        assert!(tree.duplicate_ids.is_empty());
        tree.nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let activate = |ui: &mut Ui, app: &mut App, id: &str| {
        ui.focus(app, id);
        let _ = app.update(ui.activate_focused(app));
    };
    let pick = "studio3d-buried-ligand";
    let map = "studio3d-buried-map";
    let initial = node(&mut ui, &app, map).name;
    assert!(!node(&mut ui, &app, "studio3d-buried-selection").enabled);
    activate(&mut ui, &mut app, pick);
    assert_eq!(node(&mut ui, &app, pick).checked, Some(true));
    let _ = app.studio3d_action(Action::SetMeasurementAtom("2".into()));
    activate(&mut ui, &mut app, "studio3d-measure-pick");
    assert!(
        node(&mut ui, &app, "studio3d-buried-count")
            .name
            .contains("Fe1 fixed · 10 picked")
    );
    let picked = node(&mut ui, &app, map).name;
    assert!(picked.contains("Included only"));

    activate(&mut ui, &mut app, "studio3d-steric-solid");
    let solid = node(&mut ui, &app, "studio3d-solid-map").name;
    assert!(solid.contains("Fe1") && solid.contains("Included only"));
    let count = "studio3d-solid-count";
    assert_eq!(node(&mut ui, &app, count).name, "10 atoms · 5 H included");
    for id in ["studio3d-solid-front", "studio3d-solid-back"] {
        activate(&mut ui, &mut app, id);
        assert_eq!(
            node(&mut ui, &app, "studio3d-solid-shadow").checked,
            Some(true)
        );
        assert_eq!(node(&mut ui, &app, "studio3d-solid-map").name, solid);
    }
    activate(&mut ui, &mut app, "studio3d-buried-h");
    assert_eq!(node(&mut ui, &app, count).name, "5 atoms · 0 H included");
    let picks = "studio3d-buried-count";
    assert_eq!(
        node(&mut ui, &app, picks).name,
        "Fe1 fixed · 5 picked · 5 H off"
    );
    let heavy_scope = node(&mut ui, &app, "studio3d-buried-scope").name;
    assert!(heavy_scope.contains("Included only"));
    assert!(
        !heavy_scope.contains('H') && heavy_scope.ends_with("+1"),
        "{heavy_scope}"
    );
    activate(&mut ui, &mut app, "studio3d-steric-volume");
    assert_eq!(
        node(&mut ui, &app, "studio3d-buried-h").checked,
        Some(false)
    );
    assert_eq!(
        node(&mut ui, &app, picks).name,
        "Fe1 fixed · 5 picked · 5 H off"
    );
    activate(&mut ui, &mut app, "studio3d-buried-h");
    assert_eq!(node(&mut ui, &app, picks).name, "Fe1 fixed · 10 picked");
    assert_eq!(node(&mut ui, &app, map).name, picked);
    activate(&mut ui, &mut app, "studio3d-buried-exclude");
    assert!(node(&mut ui, &app, map).name.contains("Excluded"));
    let _ = app.update(Message::Escape);
    assert_eq!(node(&mut ui, &app, pick).checked, Some(false));
    assert!(node(&mut ui, &app, map).name.contains("Excluded"));
    activate(&mut ui, &mut app, "studio3d-buried-reset");
    assert_eq!(node(&mut ui, &app, map).name, initial);
    assert!(node(&mut ui, &app, "studio3d-buried-pin").enabled);
}

#[tokio::test]
#[ignore = "Opt-in keyboard and accessibility regression for Tolman modes"]
async fn studio_tolman_modes_announce_the_measured_pose_and_return_by_keyboard() {
    use crate::app::studio3d::{Action, InspectorPage, prepare_import};
    let size = Size::new(1080., 780.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let xyz = b"7\nCH3PF2\nP 0 0 0\nC 0.82 -1.65 0\nF 0.69 0.695 -1.21\nF 0.69 0.695 1.21\nH 1.442 -1.747 0.890\nH 1.442 -1.747 -0.890\nH 0.061 -2.433 0";
    let _ = app.studio3d_action(Action::ImportedFile(
        app.tab.id,
        prepare_import("ligand.xyz".into(), xyz.to_vec()).map(Some),
    ));
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Analyze));
    let node = |ui: &mut Ui, app: &App, id: &str| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let activate = |ui: &mut Ui, app: &mut App, id: &str| {
        ui.focus(app, id);
        let _ = app.update(ui.activate_focused(app));
    };
    let current = "studio3d-tolman-current";
    let minimum = "studio3d-tolman-minimum";
    let result = "studio3d-tolman-result";
    let before = node(&mut ui, &app, result).name;
    assert_eq!(before.matches("Current geometry").count(), 1);
    assert!(before.contains("3 explicit H included"));
    assert_eq!(node(&mut ui, &app, current).checked, Some(true));
    activate(&mut ui, &mut app, minimum);
    assert_eq!(node(&mut ui, &app, minimum).checked, Some(true));
    assert_eq!(node(&mut ui, &app, current).checked, Some(false));
    let after = node(&mut ui, &app, result).name;
    assert_eq!(after.matches("Minimum cone").count(), 1);
    assert!(after.contains("3 explicit H included"));
    assert!(
        node(&mut ui, &app, "studio3d-minimum-target")
            .name
            .contains("working structure")
    );
    activate(&mut ui, &mut app, "studio3d-minimum-return");
    assert_eq!(node(&mut ui, &app, result).name, before);
    assert_eq!(node(&mut ui, &app, minimum).checked, Some(false));
}

#[tokio::test]
#[ignore = "Opt-in Studio Analyze controls and native accessibility regression"]
async fn studio_buried_volume_controls_follow_keyboard_changes() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    let size = Size::new(1080., 854.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Analyze),
        Action::SelectAtomFromList(0),
    ] {
        let _ = app.studio3d_action(action);
    }
    let node = |ui: &mut Ui, app: &App, id: &str| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let activate = |ui: &mut Ui, app: &mut App, id: &str| {
        ui.focus(app, id);
        let _ = app.update(ui.activate_focused(app));
    };
    let map = "studio3d-buried-map";
    let pin = "studio3d-buried-pin";
    let align = "studio3d-buried-align";
    let volume = "studio3d-buried-volume";
    let h = "studio3d-buried-h";
    let more = "studio3d-buried-increase";
    let less = "studio3d-buried-decrease";
    let initial = node(&mut ui, &app, map);
    assert_eq!(initial.role, reshiki::accessibility::Role::Image);
    assert!(initial.name.contains("Northwest") && initial.name.contains("southeast"));
    assert!(initial.visible_bounds.is_some());
    assert_eq!(node(&mut ui, &app, volume).checked, Some(false));
    activate(&mut ui, &mut app, align);
    assert_eq!(node(&mut ui, &app, volume).checked, Some(true));
    activate(&mut ui, &mut app, volume);
    assert_eq!(node(&mut ui, &app, volume).checked, Some(false));
    activate(&mut ui, &mut app, pin);
    let _ = app.studio3d_action(Action::SelectAtomFromList(2));
    assert_eq!(node(&mut ui, &app, map).name, initial.name);
    activate(&mut ui, &mut app, pin);
    let oxygen = node(&mut ui, &app, map).name;
    assert!(oxygen.contains("O3"));
    activate(&mut ui, &mut app, h);
    assert_eq!(node(&mut ui, &app, h).checked, Some(false));
    assert_ne!(node(&mut ui, &app, map).name, oxygen);
    activate(&mut ui, &mut app, more);
    assert!(node(&mut ui, &app, map).name.contains("3.6 Å"));
    activate(&mut ui, &mut app, less);
    assert!(node(&mut ui, &app, map).name.contains("3.5 Å"));
    for (limit, id) in [(6., more), (2., less)] {
        let _ = app.studio3d_action(Action::SetBuriedRadius(limit));
        assert!(!node(&mut ui, &app, id).enabled);
        assert!(matches!(ui.activate(&app, id), operation::Outcome::None));
    }
}

#[tokio::test]
#[ignore = "Opt-in Studio keyboard and linked drawing regression"]
async fn studio_controls_send_then_update_the_same_model_by_keyboard() {
    use crate::app::studio3d::Action;
    use reshiki::models3d::Style;

    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let drawing = app.tab.id;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio = app.tab_index(app.tab.id).unwrap();
    let send = "studio3d-send-to-2d";
    let update = "studio3d-update-2d-model";
    let empty = ui.snapshot(&app);
    let button = empty.nodes.iter().find(|n| n.id == send).unwrap();
    assert_eq!(button.name, "Send to 2D · Untitled");
    assert!(!button.enabled);
    assert!(matches!(ui.activate(&app, send), operation::Outcome::None));

    // Put one water molecule into the empty Studio tab.
    let _ = app.studio3d_action(Action::SetSolventCount("1".into()));
    let _ = app.studio3d_action(Action::PackSolvent);
    let _ = app.studio3d_action(Action::SetPeriodic(false));
    let tree = ui.snapshot(&app);
    for (id, checked) in [
        ("studio3d-style-BallAndStick", Some(true)),
        ("studio3d-style-Stick", Some(false)),
        ("studio3d-style-SpaceFilling", Some(false)),
        ("studio3d-style-Wireframe", Some(false)),
        ("studio3d-look", Some(false)),
        ("studio3d-labels", None),
        ("studio3d-hydrogens", Some(true)),
        ("studio3d-view-A", None),
        ("studio3d-view-B", None),
        ("studio3d-view-C", None),
        ("studio3d-view-Iso", None),
        ("studio3d-projection", Some(false)),
        ("studio3d-fit", None),
        (send, None),
    ] {
        let node = tree.nodes.iter().find(|n| n.id == id).expect(id);
        assert!(
            node.enabled && !node.name.is_empty() && node.visible_bounds.is_some(),
            "{node:?}"
        );
        assert_eq!(node.checked, checked, "{id}");
        assert!(
            matches!(
                ui.activate(&app, id),
                operation::Outcome::Some(Message::Studio3d(_))
            ),
            "{id}"
        );
    }
    ui.focus(&app, "studio3d-style-BallAndStick");
    ui.tab(&app, false);
    ui.assert_focused(&app, "studio3d-style-Stick");
    let _ = app.update(ui.activate_focused(&app));
    ui.focus(&app, "studio3d-labels");
    let _ = app.update(ui.activate_focused(&app));
    ui.assert_focused(&app, "studio3d-labels");
    let changed = ui.snapshot(&app);
    assert!(
        changed
            .nodes
            .iter()
            .any(|n| n.id == "studio3d-labels" && n.value.as_deref() == Some("Heteroatoms"))
    );

    ui.focus(&app, send);
    let _ = app.update(ui.activate_focused(&app));
    assert_eq!(app.tab.id, drawing, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1);
    let model = &app.tab.doc.models[0];
    assert_eq!(model.style, Style::Stick);
    let frame = model.frame_positions();
    let links = model.frame_sources();
    let update_label = format!("Update 2D model · {}", app.tab.name());

    app.select_tab(studio);
    let linked = ui.snapshot(&app);
    assert!(!linked.nodes.iter().any(|n| n.id == send));
    assert!(
        linked
            .nodes
            .iter()
            .any(|n| n.id == update && n.name == update_label && n.enabled)
    );
    let operation::Outcome::Some(style) = ui.activate(&app, "studio3d-style-Wireframe") else {
        panic!("native Studio style activation");
    };
    let _ = app.update(style);
    ui.focus(&app, update);
    let _ = app.update(ui.activate_focused(&app));
    assert_eq!(app.tab.id, drawing, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1);
    let model = &app.tab.doc.models[0];
    assert_eq!(model.style, Style::Wireframe);
    assert_eq!(model.frame_positions(), frame);
    assert_eq!(model.frame_sources(), links);
}

#[tokio::test]
#[ignore = "Opt-in periodic Studio HUD accessibility regression"]
async fn studio_controls_expose_periodic_axes_and_coordination_polyhedra() {
    use crate::app::studio3d::{Action, ViewDirection};
    let size = Size::new(1280., 820.);
    let mut ui = Ui::new(size).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let xyz = "7\nLattice=\"12 0 0 0 12 0 0 0 12\" pbc=\"T T T\"\nFe 6 6 6\nCl 4 6 6\nCl 8 6 6\nCl 6 4 6\nCl 6 8 6\nCl 6 6 4\nCl 6 6 8\n";
    app.tab.doc = reshiki::crystal::read("xyz", xyz).unwrap().0;
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tree = ui.snapshot(&app);
    let poly = "studio3d-polyhedra";
    let node = tree.nodes.iter().find(|n| n.id == poly).unwrap();
    assert_eq!(node.role, Role::ToggleButton);
    assert_eq!(node.checked, Some(true));
    ui.focus(&app, poly);
    let _ = app.update(ui.activate_focused(&app));
    assert!(
        ui.snapshot(&app)
            .nodes
            .iter()
            .any(|n| n.id == poly && n.checked == Some(false))
    );
    assert!(matches!(
        ui.activate(&app, "studio3d-view-AStar"),
        operation::Outcome::Some(Message::Studio3d(Action::LookAlong(ViewDirection::AStar)))
    ));
}

#[tokio::test]
async fn studio_particle_picker_focus_and_tab_guard() {
    use crate::app::studio3d::{Action, InspectorPage};
    let size = Size::new(1024., 640.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let open = |app: &mut App| {
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Cell));
        let _ = app.studio3d_action(Action::ToggleSection("Nanoparticles"));
        app.tab.id
    };
    let source = open(&mut app);
    let other = open(&mut app);
    app.select_tab(app.tab_index(source).unwrap());
    let opener = "studio3d-particle-table";
    let element = |ui: &mut Ui, app: &App| {
        ui.snapshot(app)
            .nodes
            .into_iter()
            .find(|n| n.id == "studio3d-particle-element")
            .unwrap()
            .value
            .unwrap()
    };
    for (id, focus) in [
        (opener, "studio3d-element-Pt"),
        ("studio3d-element-W", opener),
        (opener, "studio3d-element-W"),
    ] {
        let events = ui.click(&app, id);
        assert_eq!(events.len(), 1);
        for e in events {
            let task = app.update(e);
            ui.run_task(&mut app, task).await;
        }
        ui.assert_focused(&app, focus);
    }
    assert_eq!(element(&mut ui, &app), "W");
    for msg in ui
        .event(&app, key(Named::Escape, Modifiers::empty(), false))
        .1
    {
        let task = app.update(msg);
        ui.run_task(&mut app, task).await;
    }
    ui.assert_focused(&app, opener);
    let task = app.update(ui.activate_focused(&app));
    ui.run_task(&mut app, task).await;
    ui.assert_focused(&app, "studio3d-element-W");
    ui.focus(&app, "studio3d-element-Nd");
    let queued = ui.activate_focused(&app);
    assert!(matches!(queued, Message::Studio3d(Action::CellInput(..))));
    app.select_tab(app.tab_index(other).unwrap());
    let _ = app.update(queued);
    assert_eq!(element(&mut ui, &app), "Pt");
    app.select_tab(app.tab_index(source).unwrap());
    assert_eq!(element(&mut ui, &app), "W");
}

#[tokio::test]
async fn studio_inspector_pickers_close_on_hide_and_compact_resize() {
    use crate::app::studio3d::{Action, InspectorPage};
    let wide = Size::new(1280., 820.);
    let mut ui = Ui::with_backend(wide, Some("tiny-skia")).await;
    for (page, opener, current) in [
        (
            InspectorPage::Build,
            "studio3d-build-table",
            "studio3d-element-C",
        ),
        (
            InspectorPage::Cell,
            "studio3d-particle-table",
            "studio3d-element-Pt",
        ),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        ui.size = wide;
        let _ = app.update(Message::WindowSize(wide));
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::SelectPage(page));
        if page == InspectorPage::Cell {
            let _ = app.studio3d_action(Action::ToggleSection("Nanoparticles"));
        }
        for resize in [false, true] {
            ui.focus(&app, opener);
            let task = app.update(ui.activate_focused(&app));
            ui.run_task(&mut app, task).await;
            ui.assert_focused(&app, current);

            let lu = "studio3d-element-Lu";
            ui.focus(&app, lu);
            let queued = ui.activate_focused(&app);
            let operation::Outcome::Some(native) = ui.activate(&app, lu) else {
                panic!("missing Lu action");
            };
            let version = app.accessibility.context_version;
            let task = if resize {
                ui.size = Size::new(1024., 640.);
                app.update(Message::WindowSize(ui.size))
            } else {
                app.update(Message::ToggleInspector)
            };
            ui.run_task(&mut app, task).await;
            assert_ne!(app.accessibility.context_version, version);
            ui.assert_focused(&app, "header-inspector");
            assert!(!ui.snapshot(&app).nodes.iter().any(|n| n.id == opener
                || n.id == "studio3d-close-table"
                || n.id.starts_with("studio3d-element-")));
            assert!(matches!(ui.activate(&app, lu), operation::Outcome::None));
            let _ = app.update(queued.clone());

            let _ = app.update(Message::ToggleInspector);
            let _ = app.update(native.clone());
            assert!(matches!(ui.activate(&app, lu), operation::Outcome::None));
            ui.focus(&app, opener);
            let task = app.update(ui.activate_focused(&app));
            ui.run_task(&mut app, task).await;
            ui.assert_focused(&app, current);
            // The same node IDs now belong to a different picker opening.
            for stale in [queued, native] {
                let task = app.update(stale);
                ui.run_task(&mut app, task).await;
                ui.assert_focused(&app, current);
            }
            let task = app.update(Message::Escape);
            ui.run_task(&mut app, task).await;
            ui.assert_focused(&app, opener);
        }
        // The independent rail stays usable when the inspector is hidden.
        let rail = "studio3d-periodic-table";
        ui.focus(&app, rail);
        let task = app.update(ui.activate_focused(&app));
        ui.run_task(&mut app, task).await;
        let task = app.update(Message::ToggleInspector);
        ui.run_task(&mut app, task).await;
        assert!(matches!(
            ui.activate(&app, "studio3d-element-Lu"),
            operation::Outcome::Some(_)
        ));
        let task = app.update(Message::Escape);
        ui.run_task(&mut app, task).await;
        ui.assert_focused(&app, rail);
    }
}

mod cluster_tabs;

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
#[tokio::test]
#[ignore = "Set RESHIKI_XTB_EXECUTABLE to a native worker with xTB"]
async fn orbitals_keep_the_image_buttons_in_place_while_browsing_a_band() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};

    let size = Size::new(1360., 1024.);
    let mut ui =
        Ui::with_backend(size, std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref()).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Compute),
    ] {
        let _ = app.studio3d_action(action);
    }
    let activate = |ui: &mut Ui, app: &mut App, id: &str| {
        let operation::Outcome::Some(message) = ui.activate(app, id) else {
            panic!("missing native action for {id}")
        };
        app.update(message)
    };
    let _ = activate(&mut ui, &mut app, "studio3d-option-SetComputeTask(Neb)");
    for action in [
        Action::SetNebReactant,
        Action::SelectAtomFromList(2),
        Action::NudgeSelected([0., 0.4, 0.]),
        Action::SetNebImages("5".into()),
        Action::SetNebProduct,
    ] {
        let _ = app.studio3d_action(action);
    }
    let task = activate(&mut ui, &mut app, "studio3d-neb-preview");
    ui.run_task(&mut app, task).await;
    let _ = app.studio3d_action(Action::ToggleSection("Potential & Task"));
    let task = activate(&mut ui, &mut app, "studio3d-orbital-run");
    ui.run_task(&mut app, task).await;

    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    let mut bounds = None;
    for (step, image) in [1, 2, 3, 4, 3].into_iter().enumerate() {
        let tree = ui.snapshot(&app);
        let find = |prefix: &str| {
            tree.nodes
                .iter()
                .find(|n| n.id.starts_with(prefix))
                .unwrap_or_else(|| panic!("missing {prefix}"))
        };
        let next = find("studio3d-result-next-");
        assert_eq!(next.value, Some(format!("Image {image} of 5")));
        assert!(next.visible_bounds.is_some());
        assert_eq!(*bounds.get_or_insert(next.bounds), next.bounds);
        let homo = find("studio3d-orbital-HOMO");
        assert_eq!(homo.enabled, image == 3);
        assert_eq!(homo.name.contains("eV"), image == 3);
        if step == 4 {
            assert_eq!(find("studio3d-orbital-surface").name, "Hide surface");
            break;
        }
        let target = if image < 4 {
            next
        } else {
            let back = find("studio3d-result-orbital-return-");
            assert_eq!(back.name, "Go to image 3");
            back
        };
        let task = activate(&mut ui, &mut app, &target.id);
        ui.run_task(&mut app, task).await;
    }
}

#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
#[tokio::test]
async fn tab_switch_and_enter_cannot_start_orbitals_in_another_molecule() {
    use crate::app::studio3d::{Action, InspectorPage, Preset};
    const RUN: &str = "studio3d-orbital-run";
    let size = Size::new(1280., 920.);
    let mut ui = Ui::with_backend(size, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let [first, second] = [Preset::Benzene, Preset::Ethanol].map(|preset| {
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(preset),
            Action::SelectPage(InspectorPage::Compute),
            Action::ToggleSection("Potential & Task"),
        ] {
            let _ = app.studio3d_action(action);
        }
        app.tab.id
    });
    app.select_tab(app.tab_index(first).unwrap());
    ui.focus(&app, RUN);
    let operation::Outcome::Some(stale) = ui.activate(&app, RUN) else {
        panic!("missing orbital calculation")
    };
    let mut tree = UserInterface::build(
        app.view(),
        size,
        std::mem::take(&mut ui.cache),
        &mut ui.renderer,
    );
    let mut messages = Vec::new();
    let _ = tree.update(
        &[
            key(Named::Tab, Modifiers::CTRL, false),
            key(Named::Enter, Modifiers::empty(), false),
        ],
        mouse::Cursor::Unavailable,
        &mut ui.renderer,
        &mut iced::advanced::clipboard::Null,
        &mut messages,
    );
    ui.cache = tree.into_cache();
    assert!(matches!(
        messages.as_slice(),
        [Message::Tabs(_), Message::Studio3d(_)]
    ));
    for msg in messages {
        let _ = app.update(msg);
    }
    assert_eq!(app.tab.id, second);
    let idle = |ui: &mut Ui, app: &App| {
        ui.snapshot(app)
            .nodes
            .iter()
            .any(|n| n.id == RUN && n.enabled && !n.focused)
    };
    assert!(idle(&mut ui, &app), "activation followed the tab switch");
    app.select_tab(app.tab_index(first).unwrap());
    let _ = app.update(stale);
    assert!(idle(&mut ui, &app), "activation from an earlier visit");
}
