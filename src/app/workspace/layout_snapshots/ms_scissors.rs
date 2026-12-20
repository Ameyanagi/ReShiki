//! Exercise the real palette, viewport and canvas in a single retained tree.
use super::*;
use iced::advanced::widget::operation;
use reshiki::accessibility::Collect;

// The central single bond separates a three-chlorine envelope from a
// two-chlorine one. Keep the two rings at the document's normal bond length.
fn pentachlorobiphenyl() -> Document {
    let mut doc = Document::default();
    let mut ring = |side: f32, sites: &[usize]| {
        let center = 63. * side;
        let positions = [0., 1., 2., 3., 4., 5.].map(|i| {
            let angle = i * std::f32::consts::FRAC_PI_3;
            World::new(center - side * 42. * angle.cos(), 42. * angle.sin())
        });
        let ids = positions.map(|p| doc.add_atom("C", p));
        for (i, (&a, &b)) in ids.iter().zip(ids.iter().cycle().skip(1)).enumerate() {
            doc.add_bond(a, b, if i % 2 == 0 { 2 } else { 1 }, "plain");
        }
        for &i in sites {
            let p = positions[i];
            let cl = doc.add_atom("Cl", World::new(2. * p.x - center, 2. * p.y));
            doc.add_bond(ids[i], cl, 1, "plain");
        }
        ids[0]
    };
    let left = ring(-1., &[2, 3, 4]);
    let right = ring(1., &[2, 4]);
    doc.add_bond(left, right, 1, "plain");
    doc
}

#[tokio::test]
#[ignore = "Opt-in renderer and mouse checks. Set RESHIKI_UI_QA_DIR to keep the captures"]
async fn ms_scissors_on_the_original_canvas() {
    use crate::appearance::Mode;
    let scratch;
    let output = if let Some(dir) = std::env::var_os("RESHIKI_UI_QA_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::path::PathBuf::from(dir)
    } else {
        scratch = tempfile::tempdir().unwrap();
        scratch.path().to_owned()
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();

    let chain = |elements: &[&str]| {
        let mut doc = Document::default();
        let mut previous = None;
        for (i, element) in elements.iter().enumerate() {
            let x = (i as f32 - (elements.len() - 1) as f32 * 0.5) * 36.4;
            let id = doc.add_atom(
                element,
                World::new(x, if i % 2 == 0 { -10.5 } else { 10.5 }),
            );
            if let Some(from) = previous {
                doc.add_bond(from, id, 1, "plain");
            }
            previous = Some(id);
        }
        doc
    };
    let example = chain(&["Br", "C", "C", "C", "Cl"]);
    std::fs::write(
        output.join("halogens.rsk"),
        serde_json::to_string_pretty(&example).unwrap(),
    )
    .unwrap();
    let main = Size::new(1240., 810.);
    // Three rings drawn high and to the left on a mostly empty page.
    let mut high = Document::default();
    let mut hexagon = |x: f32, y: f32, aromatic: bool| {
        let ids = [0., 1., 2., 3., 4., 5.].map(|i| {
            let a = i * std::f32::consts::FRAC_PI_3;
            high.add_atom("C", World::new(x + 42. * a.sin(), y - 42. * a.cos()))
        });
        for (i, (&a, &b)) in ids.iter().zip(ids.iter().cycle().skip(1)).enumerate() {
            high.add_bond(a, b, if aromatic && i % 2 == 0 { 2 } else { 1 }, "plain");
        }
        ids
    };
    let dx = 63. * 3_f32.sqrt();
    let left = hexagon(-146. - dx, -215., false);
    let middle = hexagon(-146., -152., true);
    let right = hexagon(-146. + dx, -215., true);
    high.add_bond(left[2], middle[5], 1, "plain");
    high.add_bond(middle[1], right[4], 1, "plain");
    std::fs::write(output.join("high-rings.rsk"), high.file_json().unwrap()).unwrap();
    let chlorine = pentachlorobiphenyl();
    std::fs::write(
        output.join("pentachlorobiphenyl.rsk"),
        serde_json::to_string_pretty(&chlorine).unwrap(),
    )
    .unwrap();
    let mut cases = vec![
        (
            "high-rings",
            high,
            main,
            Mode::Light,
            1.,
            World::new(-194., -210.),
            World::new(25., -215.),
        ),
        (
            "multi",
            chlorine.clone(),
            main,
            Mode::Light,
            1.35,
            World::new(-11., -45.),
            World::new(11., 45.),
        ),
        (
            "chlorine",
            chlorine.clone(),
            main,
            Mode::Light,
            1.55,
            World::new(-11., -45.),
            World::new(11., 45.),
        ),
        (
            "chlorine-compact",
            chlorine,
            crate::MIN_DESKTOP_SIZE,
            Mode::Dark,
            1.,
            World::new(-11., -45.),
            World::new(11., 45.),
        ),
        (
            "two",
            example.clone(),
            main,
            Mode::Light,
            2.5,
            World::new(-27., -38.),
            World::new(-9., 38.),
        ),
        (
            "three",
            example.clone(),
            main,
            Mode::Light,
            2.5,
            World::new(-34., 0.),
            World::new(34., 0.),
        ),
        (
            "dark",
            example,
            crate::MIN_DESKTOP_SIZE,
            Mode::Dark,
            1.,
            World::new(-34., 0.),
            World::new(34., 0.),
        ),
        (
            "long",
            chain(&["C"; 13]),
            main,
            Mode::Light,
            1.,
            World::new(-90., -55.),
            World::new(-12., 55.),
        ),
        (
            "dense",
            chain(&["C"; 13]),
            main,
            Mode::Light,
            1.,
            World::new(-216., 0.),
            World::new(216., 0.),
        ),
    ];
    if let Some(path) = std::env::var_os("RESHIKI_MS_BETA_SAMPLE") {
        let beta = Document::from_json(&std::fs::read(path).unwrap()).unwrap();
        cases.push((
            "beta",
            beta,
            main,
            Mode::Light,
            0.8,
            World::new(-70., -61.),
            World::new(-3., 79.),
        ));
    }
    for (name, doc, size, mode, zoom, from, to) in cases {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        open(&mut app, doc.clone());
        app.appearance.mode = mode;
        app.window_size = size;
        app.tab.camera.zoom = zoom;
        app.tab.camera.center = World::default();
        app.tab.fit_to_view = false;
        app.tab.doc.canvas_theme = if matches!(mode, Mode::Dark) {
            reshiki::canvas_theme::CanvasTheme::Dark
        } else {
            reshiki::canvas_theme::CanvasTheme::Light
        };
        app.tab.saved = app.tab.doc.clone();
        let original = app.tab.doc.clone();
        if name == "long" {
            select_all(&mut app);
        }
        let selected = app.tab.selected.clone();
        let mut tree = Tree::empty();
        for _ in 0..3 {
            for message in pass(&app, &mut renderer, &mut tree, size, None) {
                let _ = app.update(message);
            }
        }
        let viewport = Rectangle::with_size(size);
        if matches!(name, "chlorine" | "chlorine-compact") {
            let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
            assert_eq!(app.inspector_tab, InspectorTab::IsotopeEnvelope);
            assert_eq!(app.tool, Tool::Select);
            assert!(app.tab.selected.is_empty());
            pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join(format!("intact-{name}.png"))),
            );
            let _ = app.update(Message::Inspector(InspectorTab::Properties));
        }
        let mut send = |app: &mut App, event, point| {
            let mut messages = vec![];
            let mut view = app.view();
            tree.diff(view.as_widget());
            let layout =
                view.as_widget_mut()
                    .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
            let layout = Layout::new(&layout);
            view.as_widget_mut().update(
                &mut tree,
                &event,
                layout,
                mouse::Cursor::Available(point),
                &renderer,
                &mut iced::advanced::clipboard::Null,
                &mut iced::advanced::Shell::new(&mut messages),
                &viewport,
            );
            let mut collect = Collect::new(viewport);
            view.as_widget_mut().operate(
                &mut tree,
                layout,
                &renderer,
                &mut operation::black_box(&mut collect),
            );
            let snapshot = collect.snapshot();
            let button = snapshot
                .nodes
                .iter()
                .find(|node| node.id == "tool-MsScissors")
                .and_then(|n| n.visible_bounds)
                .unwrap();
            let eraser = snapshot
                .nodes
                .iter()
                .find(|n| n.id == "tool-Erase")
                .and_then(|n| n.visible_bounds)
                .unwrap();
            assert_eq!(button.size(), eraser.size());
            assert!(
                !snapshot
                    .nodes
                    .iter()
                    .any(|n| n.id == "isotope-envelope-open")
            );
            let bounds = canvas_bounds(layout, app.viewport).unwrap();
            drop(view);
            for message in messages {
                let _ = app.update(message);
            }
            (button.center(), bounds)
        };
        use iced::keyboard::{Event::ModifiersChanged, Modifiers};
        use mouse::Button::Left;
        use mouse::Event::{ButtonPressed, ButtonReleased, CursorLeft, CursorMoved};
        let (button, _) = send(&mut app, Event::Mouse(CursorLeft), iced::Point::ORIGIN);
        send(
            &mut app,
            Event::Mouse(CursorMoved { position: button }),
            button,
        );
        send(&mut app, Event::Mouse(ButtonPressed(Left)), button);
        send(&mut app, Event::Mouse(ButtonReleased(Left)), button);
        assert_eq!(app.tool, Tool::MsScissors);
        let (_, canvas) = send(&mut app, Event::Mouse(CursorLeft), button);
        let paper = app.guides.paper(canvas);
        let camera = app.tab.camera;
        let screen = |p| camera.screen(p, paper) + Vector::new(paper.x, paper.y);
        let mut cuts = vec![(from, to)];
        if name == "multi" {
            cuts.push((World::new(-126., -22.), World::new(-126., 22.)));
        }
        for (index, (from, to)) in cuts.into_iter().enumerate() {
            let (a, b) = (screen(from), screen(to));
            if index != 0 {
                send(
                    &mut app,
                    Event::Keyboard(ModifiersChanged(Modifiers::SHIFT)),
                    a,
                );
            }
            send(&mut app, Event::Mouse(CursorMoved { position: a }), a);
            send(&mut app, Event::Mouse(ButtonPressed(Left)), a);
            send(&mut app, Event::Mouse(CursorMoved { position: b }), b);
            send(&mut app, Event::Mouse(ButtonReleased(Left)), b);
        }
        if name == "long" {
            use iced::keyboard::{self, Key, key};
            let mut press = |key: Key, code, modifiers| {
                let event = keyboard::Event::KeyPressed {
                    modified_key: key.clone(),
                    key,
                    physical_key: key::Physical::Code(code),
                    location: keyboard::Location::Standard,
                    modifiers,
                    text: None,
                    repeat: false,
                };
                send(&mut app, Event::Keyboard(event), screen(to));
            };
            // The original chain is selected. Clear the measurement and
            // exercise both ends of its local history, then restore the cut.
            press(
                Key::Named(key::Named::ArrowRight),
                key::Code::ArrowRight,
                Modifiers::empty(),
            );
            press(
                Key::Named(key::Named::Delete),
                key::Code::Delete,
                Modifiers::empty(),
            );
            let undo = Modifiers::COMMAND;
            let redo = undo | Modifiers::SHIFT;
            for modifiers in [undo, undo, undo, redo, redo, redo, undo] {
                press(Key::Character("z".into()), key::Code::KeyZ, modifiers);
            }
        }
        pass(
            &app,
            &mut renderer,
            &mut tree,
            size,
            Some(&output.join(format!("canvas-{name}.png"))),
        );
        let mut view = app.view();
        let node =
            view.as_widget_mut()
                .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
        let mut collect = Collect::new(viewport);
        view.as_widget_mut().operate(
            &mut tree,
            Layout::new(&node),
            &renderer,
            &mut operation::black_box(&mut collect),
        );
        let snapshot = collect.snapshot();
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|node| node.id == "ms-scissors-threshold"
                    && node.value.as_deref() == Some("50%"))
        );
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|node| node.id == "ms-scissors-done"
                    && node.visible_bounds.is_some_and(|r| r.width > 30.)),
            "{name} Done button clipped"
        );
        assert!(snapshot.nodes.iter().any(|n| n.id == "ms-scissors-ion"
            && n.value.as_deref() == Some("As drawn")
            && n.visible_bounds.is_some_and(|r| r.width > 60.)));
        let cards: Vec<_> = snapshot
            .nodes
            .iter()
            .filter(|node| node.id.starts_with("ms-fragment-"))
            .collect();
        let count = match name {
            "multi" | "three" | "dark" => 3,
            "dense" => 13,
            _ => 2,
        };
        assert_eq!(cards.len(), count, "{name}");
        let visible = Rectangle {
            width: app.uncovered_paper_width(paper.width),
            ..paper
        };
        for (i, node) in cards.iter().enumerate() {
            assert!(node.name.contains("Da. Isotope envelope."));
            let area = node.visible_bounds.unwrap();
            assert!(
                area.is_within(&visible),
                "{name} {area:?} outside {visible:?}"
            );
            if matches!(name, "chlorine" | "chlorine-compact") {
                // Anchor to the bottom chlorine atoms, with room for the badges.
                let lowest = screen(World::new(0., 42. * 3_f32.sqrt())).y;
                assert!(
                    (area.y - lowest - 42.).abs() < 1.,
                    "{name} {area:?} below {lowest}"
                );
                if i > 0 {
                    assert!(cards[i - 1].bounds.x < area.x);
                }
            }
            if name == "high-rings" {
                let lowest = screen(World::new(-146., -110.)).y;
                assert!(
                    (area.y - lowest - 42.).abs() < 1.,
                    "{area:?} below {lowest}"
                );
            }
            assert!(
                cards
                    .iter()
                    .take(i)
                    .all(|other| !area.intersects(&other.bounds))
            );
        }
        drop(view);
        if name == "chlorine" {
            assert!(
                cards
                    .iter()
                    .any(|node| node.name.contains("C₆H₂Cl₃, Radical, 178.922208 Da"))
            );
            assert!(
                cards
                    .iter()
                    .any(|node| node.name.contains("C₆H₃Cl₂, Radical, 144.961180 Da"))
            );
            let _ = app.update(Message::MsLabelThreshold(25));
            assert_eq!(app.toolbar.ms_label_threshold, 25);
            pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join("canvas-chlorine-25.png")),
            );
            let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
            assert_eq!(app.tool, Tool::MsScissors);
            pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join("isotope-comparison.png")),
            );
            let mut view = app.view();
            let node =
                view.as_widget_mut()
                    .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
            let mut collect = Collect::new(viewport);
            view.as_widget_mut().operate(
                &mut tree,
                Layout::new(&node),
                &renderer,
                &mut operation::black_box(&mut collect),
            );
            assert!(collect.snapshot().duplicate_ids.is_empty());
            let nodes = &collect.snapshot().nodes;
            let copy = nodes
                .iter()
                .find(|n| n.id == "identity-copy-isotope-peaks")
                .unwrap();
            let visible = copy
                .visible_bounds
                .expect("Copy peaks should be above the fold");
            // Intersecting translated f32 bounds can round a fractional pixel.
            assert!(
                (visible.height - copy.bounds.height).abs() < 0.01
                    && (visible.width - copy.bounds.width).abs() < 0.01,
                "Copy peaks clipped: {visible:?} of {:?}",
                copy.bounds
            );

            assert!(nodes.iter().any(|n| n.id == "isotope-envelope-plot"
                && n.name.contains("C₁₂H₅Cl₅")
                && n.name.contains("323.883389 Da")));
            assert_eq!(
                nodes
                    .iter()
                    .filter(|n| n.id.starts_with("ms-fragment-"))
                    .count(),
                2
            );
            for id in ["isotope-envelope-threshold", "ms-scissors-threshold"] {
                assert!(
                    nodes
                        .iter()
                        .any(|n| n.id == id && n.value.as_deref() == Some("25%"))
                );
            }
        }
        if matches!(name, "chlorine" | "chlorine-compact") {
            use crate::app::inspector::{Action, isotope_envelope::IsotopeAction};
            use reshiki_chemistry::isotopes::Ion;
            let choose = |ion| Message::InspectorAction(Action::Isotope(IsotopeAction::Ion(ion)));
            let _ = app.update(choose(Ion::Ammonium));
            pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join(format!("ammonium-{name}.png"))),
            );
            let mut view = app.view();
            let node =
                view.as_widget_mut()
                    .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
            let mut collect = Collect::new(viewport);
            view.as_widget_mut().operate(
                &mut tree,
                Layout::new(&node),
                &renderer,
                &mut operation::black_box(&mut collect),
            );
            let snap = collect.snapshot();
            assert!(snap.duplicate_ids.is_empty());
            let ions: Vec<_> = snap
                .nodes
                .iter()
                .filter(|n| n.id.starts_with("ms-fragment-"))
                .collect();
            assert_eq!(ions.len(), 2);
            for ion in ions {
                assert!(ion.name.contains("Da. [M+NH₄]⁺ m/z"), "{}", ion.name);
                assert!(ion.visible_bounds.unwrap().is_within(&visible));
            }
            if name == "chlorine" {
                assert!(snap.nodes.iter().any(|n| n.id == "isotope-envelope-plot"
                    && n.name.contains("[M+NH₄]⁺ m/z 341.917214")));
            }
            drop(view);
            let _ = app.update(choose(Ion::AsDrawn));
        }
        assert_eq!(app.tab.doc, original);
        assert_eq!(app.tab.selected, selected);
        assert!(!app.tab.history.can_undo());
        if matches!(name, "chlorine" | "chlorine-compact" | "three") {
            use crate::app::inspector::{
                Action,
                isotope_envelope::{InsertKind, IsotopeAction, Source},
            };
            let _ = app.update(Message::Tool(Tool::Select));
            let _ = app.update(Message::Inspector(InspectorTab::Properties));
            let _ = pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join(format!("retained-{name}.png"))),
            );
            let send_action = |app: &mut App, a| {
                let _ = app.update(Message::InspectorAction(Action::Isotope(a)));
                assert!(!app.error, "{}", app.status);
            };
            send_action(&mut app, IsotopeAction::Inspect(Source::Fragment(0)));
            assert_eq!(app.inspector_tab, InspectorTab::IsotopeEnvelope);
            assert_eq!(app.tool, Tool::Select);
            if name == "chlorine-compact" {
                send_action(&mut app, IsotopeAction::Format(InsertKind::Both));
            }
            let _ = pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                Some(&output.join(format!("fragment-{name}.png"))),
            );
            send_action(&mut app, IsotopeAction::InsertAll);
            assert_eq!(app.tab.doc.groups.len(), count);
            if name == "chlorine-compact" {
                let labels = app
                    .tab
                    .doc
                    .annotations
                    .iter()
                    .filter(|a| a.text.contains('\n'))
                    .map(|a| a.text.as_str())
                    .collect::<Vec<_>>();
                assert_eq!(
                    labels,
                    [
                        "178.922\n100.0%",
                        "180.919\n96.1%",
                        "144.961\n100.0%",
                        "146.958\n64.1%"
                    ]
                );
            }
            assert_eq!(
                app.tab
                    .doc
                    .graphics
                    .iter()
                    .filter(|g| g.table.is_some())
                    .count(),
                count
            );
            assert!(!app.tab.selected.is_empty());
            assert_eq!(app.tab.doc.bonds, original.bonds);
            assert_eq!(app.tab.doc.atoms, original.atoms);
            std::fs::write(
                output.join(format!("inserted-{name}.rsk")),
                app.tab.doc.file_json().unwrap(),
            )
            .unwrap();
            super::snapshot(
                &mut app,
                &mut renderer,
                size,
                &output.join(format!("selected-{name}.png")),
            );
            app.set_selection(Vec::new());
            super::snapshot(
                &mut app,
                &mut renderer,
                size,
                &output.join(format!("inserted-{name}.png")),
            );
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, original);
            assert!(!app.tab.history.can_undo());
            if name == "chlorine" {
                use reshiki_chemistry::isotopes::Ion;
                send_action(&mut app, IsotopeAction::Inspect(Source::Intact));
                send_action(&mut app, IsotopeAction::Ion(Ion::Ammonium));
                send_action(&mut app, IsotopeAction::Format(InsertKind::Both));
                send_action(&mut app, IsotopeAction::Insert);
                let saved = app.tab.doc.file_json().unwrap();
                let reopened = Document::from_json(&saved).unwrap();
                let labels: Vec<_> = reopened
                    .annotations
                    .iter()
                    .map(|a| a.text.as_str())
                    .collect();
                assert_eq!(labels.iter().filter(|&&s| s == "[M+NH₄]⁺").count(), 2);
                assert!(
                    labels
                        .windows(3)
                        .any(|w| w == ["M−2", "341.917214", "62.252"])
                );
                assert!(
                    labels
                        .windows(3)
                        .any(|w| w == ["M", "343.914313", "100.000"])
                );
                std::fs::write(output.join("ammonium-insert.rsk"), saved).unwrap();
                std::fs::write(
                    output.join("ammonium-insert.svg"),
                    reshiki::scene::svg(&reopened),
                )
                .unwrap();
                app.set_selection(Vec::new());
                super::snapshot(
                    &mut app,
                    &mut renderer,
                    size,
                    &output.join("ammonium-insert.png"),
                );
            }
        }
    }
}
