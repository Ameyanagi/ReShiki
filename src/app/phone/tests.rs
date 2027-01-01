use super::*;
use crate::canvas::Edit;
use iced::Size;
use iced::advanced::{renderer::Headless, widget::operation};
use iced_runtime::{UserInterface, user_interface::Cache};
use reshiki::accessibility::{Collect, Snapshot};

const PORTRAIT: Size = Size::new(390., 720.);
const LANDSCAPE: Size = Size::new(844., 390.);

fn app(phone: bool, read_only: bool) -> App {
    App::with_startup(crate::session::Arguments {
        phone,
        read_only,
        ..Default::default()
    })
    .0
}

fn resize(app: &mut App, window: Size) {
    let _ = app.update(Message::WindowSize(window));
    let _ = app.update(Message::Viewport(Size::new(
        window.width,
        window.height - 2. * TARGET - BAR,
    )));
}

fn aspirin(app: &mut App) {
    let file = include_bytes!("../../../website/public/examples/aspirin.rsk");
    let doc = reshiki::document::Document::from_json(file).expect("aspirin example");
    app.show_opened(doc, None);
}

async fn snapshot(app: &App, size: Size) -> Snapshot {
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("headless renderer");
    let mut ui = UserInterface::build(app.view(), size, Cache::new(), &mut renderer);
    let mut collect = Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    collect.snapshot().clone()
}

#[test]
fn only_an_editable_phone_gets_the_phone_layout() {
    for (phone, read_only, window, expected) in [
        (true, false, PORTRAIT, true),
        (true, false, LANDSCAPE, true),
        (true, false, Size::new(820., 1180.), false),
        (true, true, PORTRAIT, false),
        (false, false, PORTRAIT, false),
    ] {
        let mut app = app(phone, read_only);
        let _ = app.update(Message::WindowSize(window));
        assert_eq!(
            app.phone_layout(),
            expected,
            "{phone} {read_only} {window:?}"
        );
    }
}

#[test]
fn a_phone_changes_an_atom_undoes_it_and_keeps_the_drawing_uncovered() {
    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    let opened = app.tab.doc.clone();
    let atom = opened.atoms[0].id;

    let _ = app.update(Message::Canvas(Edit::Select(vec![atom])));
    assert!(!app.inspector_open);
    let _ = app.update(Message::Charge(1));
    assert_eq!(app.tab.doc.atom(atom).unwrap().charge, 1);
    let _ = app.update(Message::Undo);
    assert!(crate::app::same_drawing(&app.tab.doc, &opened));

    let _ = app.update(Message::Tool(Tool::RingPreset(rings::Preset::Benzene)));
    assert!(!app.inspector_open);
}

#[test]
fn a_chosen_command_runs_and_closes_the_sheet() {
    let mut app = app(true, false);
    let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Elements))));
    assert_eq!(app.phone.sheet, Some(Sheet::Elements));
    let _ = app.update(choose(Message::Element("P".into())));
    assert_eq!(app.phone.sheet, None);
    assert_eq!((app.tool, app.element.as_str()), (Tool::Atom, "P"));
}

#[test]
fn turning_the_phone_refits_the_same_drawing() {
    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    let doc = app.tab.doc.clone();
    for window in [LANDSCAPE, PORTRAIT] {
        resize(&mut app, window);
        assert!(crate::app::same_drawing(&app.tab.doc, &doc));
        let (lo, hi) = app.display_document().bounds();
        assert!((hi.x - lo.x) * app.tab.camera.zoom <= app.viewport.width);
        assert!((hi.y - lo.y) * app.tab.camera.zoom <= app.viewport.height);
    }
}

#[tokio::test]
#[ignore = "requires a renderer"]
async fn every_phone_control_is_visible_and_large_enough_to_tap() {
    for size in [
        Size::new(360., 640.),
        PORTRAIT,
        Size::new(430., 932.),
        LANDSCAPE,
        SHORT_LANDSCAPE,
    ] {
        let mut app = app(true, false);
        resize(&mut app, size);
        aspirin(&mut app);
        for tool in [
            Tool::Select,
            Tool::Atom,
            Tool::Bond(1),
            Tool::Ring,
            Tool::Erase,
        ] {
            app.tool = tool;
            for sheet in [
                None,
                Some(Sheet::Menu),
                Some(Sheet::Elements),
                Some(Sheet::Properties),
            ] {
                app.phone.sheet = sheet;
                let snapshot = snapshot(&app, size).await;
                assert!(snapshot.duplicate_ids.is_empty());
                let controls: Vec<_> = snapshot
                    .nodes
                    .iter()
                    .filter(|node| node.id.starts_with("phone-"))
                    .collect();
                assert!(!controls.is_empty());
                for node in controls {
                    // Rows of a long menu can be scrolled out of view.
                    let Some(shown) = node.visible_bounds else {
                        assert!(sheet.is_some(), "{} is hidden at {size:?}", node.id);
                        continue;
                    };
                    assert!(shown.x >= 0. && shown.x + shown.width <= size.width + 0.5);
                    if sheet.is_none() {
                        assert!(shown.width >= 40. && shown.height >= 44., "{}", node.id);
                    }
                }
            }
        }
    }
}

#[test]
fn turning_or_resizing_a_phone_drops_input_from_the_old_layout() {
    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    app.tool = Tool::Atom;
    let doc = app.tab.doc.clone();
    for window in [LANDSCAPE, PORTRAIT, Size::new(390., 600.)] {
        let stale = app.canvas_scope();
        let _ = app.update(Message::WindowSize(window));
        assert_ne!(app.canvas_scope(), stale);
        let click = Edit::Click(reshiki::document::Point::new(400., 400.));
        let _ = app.update(Message::CanvasInput(stale, click));
        assert!(crate::app::same_drawing(&app.tab.doc, &doc));
        // The same size again interrupts nothing.
        let scope = app.canvas_scope();
        let _ = app.update(Message::WindowSize(window));
        assert_eq!(app.canvas_scope(), scope);
    }

    let mut desktop = self::app(false, false);
    let scope = desktop.canvas_scope();
    let _ = desktop.update(Message::WindowSize(LANDSCAPE));
    assert_eq!(desktop.canvas_scope(), scope);
}

#[test]
fn opening_a_sheet_ends_the_canvas_gesture_and_owns_input() {
    for sheet in [Sheet::Menu, Sheet::Elements] {
        let mut app = app(true, false);
        resize(&mut app, PORTRAIT);
        let scope = app.canvas_scope();
        assert!(!app.modal_dialog_open());
        let _ = app.update(Message::Phone(Action::Show(Some(sheet))));
        assert_ne!(app.canvas_scope(), scope);
        assert!(app.modal_dialog_open());
        let _ = app.update(Message::Phone(Action::Show(None)));
        assert!(!app.modal_dialog_open());
    }
}

#[tokio::test]
#[ignore = "requires a renderer"]
async fn a_connected_keyboard_cannot_edit_behind_a_sheet() {
    use iced::Event;
    use iced::keyboard::{Key, Modifiers, key::Named};

    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    app.tool = Tool::Select;
    let atom = app.tab.doc.atoms[0].id;
    app.set_selection(vec![atom]);
    let _ = app.update(Message::Charge(1));
    let doc = app.tab.doc.clone();
    let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Menu))));

    let mut ui = crate::app::shortcut_focus_tests::Ui::new().await;
    let mut press = |app: &mut App, key: Key, modifiers| {
        let event = Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        });
        let (status, messages) = ui.event(app, event, iced::mouse::Cursor::Unavailable);
        if app.phone.sheet.is_some() {
            assert_eq!(status, iced::event::Status::Captured);
        }
        for message in messages {
            let _ = app.update(message);
        }
    };
    press(&mut app, Key::Named(Named::Delete), Modifiers::empty());
    press(&mut app, Key::Character("z".into()), Modifiers::COMMAND);
    assert!(crate::app::same_drawing(&app.tab.doc, &doc));
    assert_eq!(app.phone.sheet, Some(Sheet::Menu));

    press(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert_eq!(app.phone.sheet, None);
    // The first Delete only clears the atom's charge, as on a computer.
    press(&mut app, Key::Named(Named::Delete), Modifiers::empty());
    assert_eq!(app.tab.doc.atom(atom).map(|atom| atom.charge), Some(0));
    press(&mut app, Key::Named(Named::Delete), Modifiers::empty());
    assert!(app.tab.doc.atom(atom).is_none());
}

#[test]
fn a_sheet_closes_when_the_page_opens_another_drawing() {
    for sheet in [Sheet::Menu, Sheet::Elements, Sheet::Properties] {
        let mut app = app(true, false);
        resize(&mut app, PORTRAIT);
        aspirin(&mut app);
        let _ = app.update(Message::Phone(Action::Show(Some(sheet))));
        app.phone_settle();
        assert_eq!(app.phone.sheet, Some(sheet));

        // A refused load keeps the drawing, and so the sheet.
        let stale = app.host_front();
        app.tab.revision += 1;
        let doc = app.tab.doc.clone();
        assert!(
            app.host_load(doc.clone(), vec![], None, Some(&stale))
                .is_err()
        );
        app.phone_settle();
        assert_eq!(app.phone.sheet, Some(sheet));

        let front = app.host_front();
        app.host_load(doc, vec![], None, Some(&front)).unwrap();
        app.phone_settle();
        assert_eq!(app.phone.sheet, None);
    }
}

#[test]
fn properties_describe_the_drawing_or_the_selection() {
    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    app.appearance.two_decimal_weight = false;
    let open = |app: &mut App| {
        // As the menu's row does.
        let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Menu))));
        let _ = app.update(choose(Message::Phone(Action::Show(Some(
            Sheet::Properties,
        )))));
        assert_eq!(app.phone.sheet, Some(Sheet::Properties));
        assert!(!app.inspector_open);
    };
    let whole = ["C₉H₈O₄", "180.159", "180.04226"].map(String::from);

    open(&mut app);
    let shown = app.phone.properties.as_ref().unwrap();
    assert_eq!(shown.scope, "Whole drawing");
    assert_eq!(shown.values, Ok(whole.clone()));
    assert_eq!(shown.note, None);
    assert_eq!(app.status, "Whole drawing · C₉H₈O₄ · 180.159 g/mol");
    // Nothing starts for the side panel, which stays shut.
    assert_eq!(app.properties_subscription().units(), 0);

    // The values follow a change made under the sheet, such as the page's Undo.
    let atom = app.tab.doc.atoms[0].id;
    let original = app.tab.doc.clone();
    app.tab.doc.atom_mut(atom).unwrap().isotope = 13;
    app.tab.revision += 1;
    app.phone_settle();
    let shown = app.phone.properties.as_ref().unwrap();
    assert_ne!(shown.values, Ok(whole.clone()));
    app.tab.doc = original;
    app.tab.revision += 1;

    app.set_selection(vec![atom]);
    open(&mut app);
    let shown = app.phone.properties.as_ref().unwrap();
    assert_eq!(shown.scope, "Selection");
    assert!(shown.values.is_ok());
    assert_ne!(shown.values, Ok(whole));
    assert_eq!(shown.note, Some("Implicit H recalculated at cut bonds"));
}

#[test]
fn properties_say_what_they_cannot_calculate() {
    use reshiki::document::{Document, Point};

    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    let open = |app: &mut App| {
        let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Properties))));
        app.phone.properties.take().unwrap()
    };
    app.show_opened(Document::default(), None);
    let shown = open(&mut app);
    assert_eq!(shown.values, Err("Draw or open a molecule first.".into()));
    assert_eq!(app.status, "Draw or open a molecule first.");

    let mut doc = Document::default();
    let atom = doc.add_atom("C", Point::default());
    doc.atom_mut(atom).unwrap().purpose = reshiki::purpose::Purpose::Illustration;
    app.show_opened(doc, None);
    let shown = open(&mut app);
    assert_eq!(
        shown.values,
        Err("Illustrations have no molecular properties.".into())
    );

    // Attachment points in the drawing do not bring its illustrations back.
    let mut doc = Document::default();
    let ring = reshiki::editing::ring(&mut doc, Point::default(), 6, false, 42.);
    let multi = reshiki::attachments::Kind::MultiCenter;
    reshiki::attachments::add(&mut doc, &ring, multi).unwrap();
    let picture = reshiki::editing::ring(&mut doc, Point::new(300., 0.), 5, false, 42.);
    let illustration = reshiki::purpose::Purpose::Illustration;
    reshiki::purpose::set(&mut doc, &picture, illustration);
    app.show_opened(doc, None);
    let shown = open(&mut app);
    assert_eq!(shown.values.unwrap()[0], "C₆H₁₂");
    assert_eq!(shown.note, Some("Attachment points excluded"));

    // An attachment only in the picture leaves an ordinary drawing: a plain
    // ring, or five bonds to carbon, where only the drawn atoms can be counted.
    let mut plain = Document::default();
    reshiki::editing::ring(&mut plain, Point::default(), 6, false, 42.);
    let mut drawn = Document::default();
    let carbon = drawn.add_atom("C", Point::default());
    for i in 0..5 {
        let angle = std::f32::consts::TAU * i as f32 / 5.;
        let ligand = drawn.add_atom("F", Point::new(angle.cos() * 42., angle.sin() * 42.));
        drawn.add_bond(carbon, ligand, 1, "plain");
    }
    for (doc, formula, note) in [
        (plain, "C₆H₁₂", None),
        (drawn, "CF₅", Some("Drawn atoms only")),
    ] {
        for pictured in [false, true] {
            let mut doc = doc.clone();
            if pictured {
                let picture = reshiki::editing::ring(&mut doc, Point::new(300., 0.), 5, false, 42.);
                reshiki::attachments::add(&mut doc, &picture, multi).unwrap();
                reshiki::purpose::set(&mut doc, &picture, illustration);
            }
            app.show_opened(doc, None);
            let shown = open(&mut app);
            assert_eq!(shown.values.unwrap()[0], formula, "{pictured}");
            assert_eq!(shown.note, note, "{pictured}");
        }
    }
}

#[test]
fn properties_ignore_unrelated_attachments_for_a_selection() {
    use reshiki::{
        attachments::Kind,
        document::{Document, Point},
        purpose::Purpose,
    };

    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::default());
    let c = doc.add_atom("C", Point::new(42., 0.));
    let o = doc.add_atom("O", Point::new(84., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.add_bond(c, o, 2, "plain");
    for atom in &mut doc.atoms {
        atom.no_implicit = true;
        atom.explicit_h = [(n, 2), (c, 1)]
            .into_iter()
            .find_map(|(id, h)| (id == atom.id).then_some(h))
            .unwrap_or(0);
    }
    let picture = reshiki::editing::ring(&mut doc, Point::new(300., 0.), 5, false, 42.);
    let point = reshiki::attachments::add(&mut doc, &picture, Kind::MultiCenter).unwrap();
    reshiki::purpose::set(&mut doc, &picture, Purpose::Illustration);

    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    app.appearance.two_decimal_weight = false;
    app.show_opened(doc, None);
    let open = |app: &mut App| {
        let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Properties))));
        app.phone.properties.take().unwrap()
    };

    // Selecting N caps its cut bond normally instead of taking the attachment path.
    app.set_selection(vec![n]);
    let shown = open(&mut app);
    assert_eq!(shown.scope, "Selection");
    let values = shown.values.unwrap();
    assert_eq!((values[0].as_str(), values[1].as_str()), ("H₃N", "17.031"));
    assert_eq!(shown.note, Some("Implicit H recalculated at cut bonds"));
    assert_eq!(
        app.status,
        "Selection · H₃N · 17.031 g/mol · Implicit H recalculated at cut bonds"
    );

    // Selecting the attachment centroid or all of its target members keeps
    // attachment composition.
    for selection in [vec![point], picture.clone()] {
        app.set_selection(selection);
        let shown = open(&mut app);
        assert_eq!(shown.scope, "Selection");
        assert_eq!(shown.values.unwrap()[0], "C₅H₁₀");
        assert_eq!(shown.note, Some("Attachment points excluded"));
    }

    // With a chemical attachment elsewhere, the whole drawing still uses
    // attachment composition while selecting N still calculates normally.
    reshiki::purpose::set(&mut app.tab.doc, &picture, Purpose::Chemistry);
    app.tab.revision += 1;
    app.set_selection(vec![]);
    let shown = open(&mut app);
    assert_eq!(shown.scope, "Whole drawing");
    assert_eq!(shown.values.unwrap()[0], "C₆H₁₃NO");
    assert_eq!(shown.note, Some("Attachment points excluded"));

    app.set_selection(vec![n]);
    let shown = open(&mut app);
    assert_eq!(shown.scope, "Selection");
    let values = shown.values.unwrap();
    assert_eq!((values[0].as_str(), values[1].as_str()), ("H₃N", "17.031"));
    assert_eq!(shown.note, Some("Implicit H recalculated at cut bonds"));
}

/// The phone's window on its side with the page's notice above it.
const SHORT_LANDSCAPE: Size = Size::new(740., 219.);

struct Ui {
    renderer: iced::Renderer,
    cache: Cache,
}

impl Ui {
    async fn new() -> Self {
        Self {
            renderer: <iced::Renderer as Headless>::new(
                iced::Font::with_name(reshiki::style::ui_font_family()),
                iced::Pixels(16.),
                None,
            )
            .await
            .expect("headless renderer"),
            cache: Cache::new(),
        }
    }

    fn event(&mut self, app: &App, event: iced::Event, at: iced::Point) -> Vec<Message> {
        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(app.view(), SHORT_LANDSCAPE, cache, &mut self.renderer);
        let mut messages = Vec::new();
        let _ = ui.update(
            &[event],
            iced::mouse::Cursor::Available(at),
            &mut self.renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        self.cache = ui.into_cache();
        messages
    }

    fn bounds(&mut self, app: &App, id: &str) -> iced::Rectangle {
        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(app.view(), SHORT_LANDSCAPE, cache, &mut self.renderer);
        let mut collect = Collect::new(iced::Rectangle::with_size(SHORT_LANDSCAPE));
        ui.operate(&self.renderer, &mut operation::black_box(&mut collect));
        self.cache = ui.into_cache();
        let nodes = &collect.snapshot().nodes;
        nodes.iter().find(|node| node.id == id).unwrap().bounds
    }

    /// One finger going down at the first point, through the others and up.
    fn drag(&mut self, app: &App, path: &[iced::Point]) -> Vec<Message> {
        use iced::touch::{Event, Finger};
        let id = Finger(1);
        let mut messages = Vec::new();
        for (i, &position) in path.iter().enumerate() {
            let event = if i == 0 {
                Event::FingerPressed { id, position }
            } else {
                Event::FingerMoved { id, position }
            };
            messages.extend(self.event(app, iced::Event::Touch(event), position));
        }
        let position = *path.last().unwrap();
        let lift = Event::FingerLifted { id, position };
        messages.extend(self.event(app, iced::Event::Touch(lift), position));
        messages
    }
}

#[tokio::test]
#[ignore = "requires a renderer"]
async fn a_swipe_from_a_button_scrolls_the_sheet_and_a_tap_presses_it() {
    use iced::{Vector, mouse};

    let chosen = |messages: &[Message]| matches!(messages, [Message::Phone(Action::Choose(_))]);
    for (sheet, id) in [
        (Sheet::Menu, "phone-open"),
        (Sheet::Elements, "phone-element-Li"),
    ] {
        let mut app = app(true, false);
        resize(&mut app, SHORT_LANDSCAPE);
        let _ = app.update(Message::Phone(Action::Show(Some(sheet))));
        let mut ui = Ui::new().await;
        let before = ui.bounds(&app, id);
        let from = before.center();
        let up = |distance| from - Vector::new(0., distance);

        assert!(ui.drag(&app, &[from, up(20.), up(40.)]).is_empty());
        let moved = before.y - ui.bounds(&app, id).y;
        assert!((moved - 40.).abs() < 0.5, "{sheet:?} scrolled {moved}");
        // Back again: a finger returning to its button is still a swipe.
        assert!(ui.drag(&app, &[up(40.), from, up(40.), from]).is_empty());
        assert!((ui.bounds(&app, id).y - before.y).abs() < 0.5);

        // A trembling finger still taps, once.
        assert!(chosen(&ui.drag(&app, &[from, up(3.)])));
        // A lost finger does not.
        let (finger, position) = (iced::touch::Finger(1), from);
        for event in [
            iced::touch::Event::FingerPressed {
                id: finger,
                position,
            },
            iced::touch::Event::FingerLost {
                id: finger,
                position,
            },
        ] {
            assert!(ui.event(&app, iced::Event::Touch(event), from).is_empty());
        }

        // Nor does one whose last move arrives only with its lift.
        let end = up(50.);
        for (event, at) in [
            (
                iced::touch::Event::FingerPressed {
                    id: finger,
                    position,
                },
                from,
            ),
            (
                iced::touch::Event::FingerMoved {
                    id: finger,
                    position: up(3.),
                },
                up(3.),
            ),
            (
                iced::touch::Event::FingerLifted {
                    id: finger,
                    position: end,
                },
                end,
            ),
        ] {
            assert!(ui.event(&app, iced::Event::Touch(event), at).is_empty());
        }

        let at = ui.bounds(&app, id).center();
        let left = mouse::Button::Left;
        let press = iced::Event::Mouse(mouse::Event::ButtonPressed(left));
        let release = iced::Event::Mouse(mouse::Event::ButtonReleased(left));
        assert!(ui.event(&app, press, at).is_empty());
        assert!(chosen(&ui.event(&app, release, at)));
    }
}

#[tokio::test]
async fn select_row_properties_shortcut_tracks_scope_state_and_bounds() {
    use crate::app::drawing_polish_qa::Ui as HeadlessUi;

    let shortcut = |ui: &mut HeadlessUi, app: &App| {
        let snap = ui.semantics(app);
        assert!(snap.duplicate_ids.is_empty());
        snap.nodes
            .into_iter()
            .find(|node| node.id == "phone-select-properties")
    };
    for size in [Size::new(360., 640.), Size::new(600., 360.)] {
        let mut ui = HeadlessUi::with_backend(size, false, Some("tiny-skia")).await;
        let mut app = app(true, false);
        resize(&mut app, size);
        app.tool = Tool::Select;

        let empty = shortcut(&mut ui, &app).expect("shortcut on empty drawing");
        assert!(!empty.enabled);
        let shown = empty.visible_bounds.expect("visible on empty drawing");
        assert!(shown.x >= 0. && shown.x + shown.width <= size.width + 0.5);
        assert!(shown.width >= 40. && shown.height >= 44.);

        aspirin(&mut app);
        app.tool = Tool::Select;
        let atom = app.tab.doc.atoms[0].id;
        for (selection, scope) in [(vec![], "Whole drawing"), (vec![atom], "Selection")] {
            app.set_selection(selection);
            let node = shortcut(&mut ui, &app).expect("shortcut in Select");
            assert!(node.enabled);
            assert_eq!(node.role, reshiki::accessibility::Role::Button);
            let shown = node.visible_bounds.expect("visible in Select");
            assert!(shown.x >= 0. && shown.x + shown.width <= size.width + 0.5);
            assert!(shown.width >= 40. && shown.height >= 44.);
            ui.activate(&mut app, "phone-select-properties");
            assert_eq!(app.phone.sheet, Some(Sheet::Properties));
            assert_eq!(app.phone.properties.as_ref().unwrap().scope, scope);
            let _ = app.update(Message::Phone(Action::Show(None)));
        }

        let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
        let _ = app.update(Message::Canvas(Edit::SelectBond(
            a,
            b,
            reshiki::document::Point::default(),
        )));
        assert!(app.selected_bond().is_some());
        assert!(shortcut(&mut ui, &app).is_none());

        app.tool = Tool::Text;
        for selection in [vec![], vec![atom]] {
            app.set_selection(selection);
            assert!(shortcut(&mut ui, &app).is_none());
        }
    }
}

#[tokio::test]
async fn fit_is_in_the_menu_and_brings_a_lost_drawing_back() {
    use crate::app::drawing_polish_qa::Ui as HeadlessUi;

    let mut ui = HeadlessUi::with_backend(PORTRAIT, false, Some("tiny-skia")).await;
    let mut app = app(true, false);
    resize(&mut app, PORTRAIT);
    aspirin(&mut app);
    let atom = app.tab.doc.atoms[0].id;
    app.set_selection(vec![atom]);
    let doc = app.tab.doc.clone();
    let _ = app.update(Message::Fit);
    let fitted = app.tab.camera;

    let ids = |ui: &mut HeadlessUi, app: &App| -> Vec<String> {
        let nodes = ui.semantics(app).nodes.into_iter();
        nodes.map(|node| node.id).collect()
    };
    // A connected keyboard can choose Text, which has no shortcut to Properties.
    for tool in [Tool::Select, Tool::Text] {
        app.tool = tool;
        let shown = ids(&mut ui, &app);
        for id in ["phone-menu", "phone-undo", "phone-redo"] {
            assert!(shown.iter().any(|shown| shown == id), "{id}");
        }
        assert!(!shown.iter().any(|id| id == "phone-fit"));
        let shortcut = shown.iter().any(|id| id == "phone-select-properties");
        assert_eq!(shortcut, tool == Tool::Select);
    }

    // From the menu, and as the drawing sends it after a double tap.
    for menu in [true, false] {
        app.tab.camera.center = reshiki::document::Point::new(9000., 9000.);
        app.tab.camera.zoom = 4.;
        if menu {
            let _ = app.update(Message::Phone(Action::Show(Some(Sheet::Menu))));
            let shown = ids(&mut ui, &app);
            let at = |id| shown.iter().position(|shown| shown == id).unwrap();
            assert_eq!(at("phone-fit"), at("phone-properties") + 1);
            ui.activate(&mut app, "phone-fit");
        } else {
            let _ = app.update(Message::Canvas(Edit::Fit));
        }
        assert_eq!(app.phone.sheet, None);
        assert_eq!(app.tab.camera.center, fitted.center);
        assert_eq!(app.tab.camera.zoom, fitted.zoom);
        assert!(crate::app::same_drawing(&app.tab.doc, &doc));
        assert_eq!(app.tab.selected, [atom]);
    }
}

#[test]
fn a_tap_on_empty_phone_paper_leaves_no_keyboard_crosshair() {
    use reshiki::{document::Point, keyboard_drawing::Target};

    for phone in [true, false] {
        let mut app = app(phone, false);
        resize(&mut app, PORTRAIT);
        aspirin(&mut app);
        app.tool = Tool::Select;
        let (id, position) = (app.tab.doc.atoms[0].id, app.tab.doc.atoms[0].position);
        let blank = Point::new(9000., 9000.);

        // The crosshair on an atom stays, and so does the desktop's on paper.
        let _ = app.update(Message::Canvas(Edit::SelectAt(vec![id], position)));
        assert!(app.keyboard_marker_visible());
        let _ = app.update(Message::Canvas(Edit::SelectAt(vec![], blank)));
        assert_eq!(app.keyboard_marker_visible(), !phone);
        // As a pinch after the tap does, which also ends pointer ownership.
        let _ = app.update(Message::Canvas(Edit::Hover(None)));
        assert_eq!(app.keyboard_marker_visible(), !phone);
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(blank));

        // A connected keyboard still draws there, and its use shows the point.
        let _ = app.update(Message::ContextKey("[".into()));
        assert!(app.keyboard_marker_visible());
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(blank));
        let atoms = app.tab.doc.atoms.len();
        let _ = app.update(Message::ContextKey("1".into()));
        assert!(app.tab.doc.atoms.len() > atoms);
        assert!(app.keyboard_marker_visible());
    }
}
