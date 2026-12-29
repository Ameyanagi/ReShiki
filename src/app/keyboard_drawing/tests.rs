use super::*;
use crate::canvas::Edit;

fn app() -> App {
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    app.tab.busy = false;
    app.tab.camera.center = Point::new(137., -83.);
    app.tab.bond_drawing.length = 42.;
    app.sync_keyboard_drawing();
    app
}

#[test]
fn pointer_hotspot_ignores_clipped_table_atoms_and_bonds() {
    use reshiki::graphics::{
        Graphic, GraphicKind,
        table::{Cell, Table},
    };
    let mut app = app();
    let mut doc = Document::default();
    let point = Point::new(140., 50.);
    let hidden = doc.add_atom("N", point);
    let visible = doc.add_atom("N", point);
    let mut graphic = Graphic::dragged(
        1000,
        GraphicKind::Rectangle,
        Point::default(),
        Point::new(200., 100.),
        Default::default(),
        Default::default(),
        false,
    );
    graphic.kind = GraphicKind::Table;
    graphic.table = Some(Box::new(Table {
        cells: vec![Cell {
            id: 1,
            lo: Point::default(),
            hi: Point::new(0.5, 1.),
            members: vec![hidden],
            borders: vec![],
        }],
    }));
    doc.graphics.push(graphic);
    app.tab.doc = doc;
    assert_eq!(app.keyboard_target_at(point), Target::Atom(visible));
    app.tab.doc.atoms.retain(|atom| atom.id != visible);
    assert_eq!(app.keyboard_target_at(point), Target::Blank(point));

    let a = app.tab.doc.add_atom("C", Point::new(110., 80.));
    let b = app.tab.doc.add_atom("C", Point::new(170., 80.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.graphics[0].table.as_mut().unwrap().cells[0]
        .members
        .extend([a, b]);
    let point = Point::new(140., 80.);
    assert_eq!(app.keyboard_target_at(point), Target::Blank(point));
}

#[test]
fn blank_letters_and_growth_do_not_need_hover_and_restore_cursor_with_history() {
    let mut app = app();
    assert!(
        app.keyboard_drawing_active(),
        "Select enables keyboard drawing by default"
    );
    let _ = app.context_key("n");
    let Target::Atom(start) = app.tab.keyboard_drawing.target() else {
        panic!("Active atom");
    };
    assert_eq!(app.tab.doc.atom(start).unwrap().element, "N");
    assert_eq!(
        app.tab.doc.atom(start).unwrap().position,
        Point::new(137., -83.)
    );
    assert!(app.tab.hover.is_none());
    let _ = app.context_key("1");
    let Target::Atom(end) = app.tab.keyboard_drawing.target() else {
        panic!("Growth endpoint");
    };
    assert_ne!(start, end);
    assert_eq!(app.tab.doc.atoms.len(), 2);
    let grown = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.atoms.len(), 1);
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(start));
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, grown);
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(end));
    assert!(app.tab.hover.is_none());
}

#[test]
fn new_and_loaded_tabs_follow_the_windows_keyboard_drawing_choice() {
    let mut app = app();
    let _ = app.context_key("n");
    let first_tab = app.tab.id;
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert!(!app.tab.keyboard_drawing.enabled());
    let _ = app.update(Message::New);
    assert_ne!(app.tab.id, first_tab);
    assert!(!app.tab.keyboard_drawing.enabled());
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert!(app.keyboard_drawing_active());
    assert!(matches!(
        app.tab.keyboard_drawing.target(),
        Target::Blank(_)
    ));
    let _ = app.context_key("6");
    assert_eq!(app.tab.doc.atoms.len(), 6);
    assert!(app.tab.hover.is_none());
    let _ = app.update(Message::Tabs(super::super::tabs::Action::Cycle(false)));
    assert_eq!(app.tab.id, first_tab);
    assert!(app.keyboard_drawing_active());

    let (mut loaded, _) = App::new();
    loaded.tab.busy = false;
    let atom = loaded.tab.doc.add_atom("O", Point::new(137., -83.));
    loaded.tab.file_epoch += 1;
    loaded.sync_keyboard_drawing();
    assert!(loaded.keyboard_drawing_active());
    assert_eq!(loaded.tab.keyboard_drawing.target(), Target::Atom(atom));
    assert_eq!(
        loaded.tab.keyboard_drawing.marker_point(&loaded.tab.doc),
        None
    );
    // The canvas still routes a stationary first click to its world point.
    assert!(loaded.tab.keyboard_drawing.point(&loaded.tab.doc).is_some());
    let _ = loaded.context_key("n");
    assert_eq!(loaded.tab.doc.atom(atom).unwrap().element, "N");
    assert_eq!(
        loaded.tab.keyboard_drawing.marker_point(&loaded.tab.doc),
        Some(loaded.tab.doc.atom(atom).unwrap().position)
    );
    assert!(loaded.tab.hover.is_none());
}

#[test]
fn the_choice_covers_every_tab_and_keeps_each_drawings_target_and_mark() {
    use super::super::tabs::Action as Tabs;
    fn all(app: &App, enabled: bool) -> bool {
        app.strip()
            .all(|tab| tab.keyboard_drawing.enabled() == enabled)
    }
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(200., 0.));
    app.tab.saved = app.tab.doc.clone();
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(b), &app.tab.doc);
    app.tab.keyboard_drawing.mark(a);
    let first = app.tab.id;
    let drawing = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::Tabs(Tabs::New));
    assert_eq!(app.strip().count(), 2);

    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert!(all(&app, false));
    let _ = app.update(Message::Tabs(Tabs::New));
    app.show_opened(Document::default(), Some("opened.rsk".into()));
    assert!(
        all(&app, false),
        "New and opened drawings follow the window"
    );
    let _ = app.close_active_tab();
    app.reset_tab();
    assert!(all(&app, false));

    // The marked drawing keeps its target and mark in front as behind.
    for _ in 0..2 {
        let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
        assert!(all(&app, true));
        let _ = app.update(Message::Tabs(Tabs::Select(first)));
        assert!(app.keyboard_drawing_active());
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(b));
        assert_eq!(app.tab.keyboard_drawing.marked(), Some(a));
        let _ = app.update(Message::KeyboardDrawing(Action::Leave));
        assert!(all(&app, false));
    }
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());
    assert!(app.appearance.keyboard_drawing, "The startup default stays");
}

#[test]
fn switching_tabs_never_shows_an_outdated_on_or_off_message() {
    use super::super::tabs::Action as Tabs;
    let mut app = app();
    let first = app.tab.id;
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert_eq!(app.status, "Keyboard drawing off");
    let _ = app.update(Message::Tabs(Tabs::New));
    let second = app.tab.id;
    app.status = "Unrelated".into();
    let _ = app.update(Message::Tabs(Tabs::New));
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert_eq!(app.status, "Keyboard drawing on");
    let _ = app.update(Message::Tabs(Tabs::Select(second)));
    assert_eq!(app.status, "Unrelated");
    let _ = app.update(Message::Tabs(Tabs::Select(first)));
    assert!(app.tab.keyboard_drawing.enabled());
    assert_eq!(app.status, "Keyboard drawing on");
}

#[test]
fn settings_choose_how_the_window_starts_without_switching_open_tabs() {
    use super::super::settings_page::{Action as Settings, Section};
    let preferences = crate::appearance::Settings {
        keyboard_drawing: false,
        ..Default::default()
    };
    let (mut app, _) = App::with_preferences(Default::default(), preferences, Default::default());
    assert!(!app.tab.keyboard_drawing.enabled());
    let _ = app.update(Message::New);
    let _ = app.close_active_tab();
    assert!(!app.tab.keyboard_drawing.enabled());
    let _ = app.update(Message::Settings(Settings::KeyboardDrawing(true)));
    assert!(app.appearance.keyboard_drawing);
    assert!(!app.tab.keyboard_drawing.enabled(), "Only the next start");
    let _ = app.update(Message::Settings(Settings::KeyboardDrawing(false)));
    let _ = app.update(Message::Settings(Settings::Restore(Section::Drawing)));
    assert!(app.appearance.keyboard_drawing);
    assert!(!app.dirty());
}

#[test]
fn applying_a_text_label_keeps_the_hotspot_hidden_until_pointer_motion() {
    use super::super::inline_text::Action as Inline;
    let mut app = app();
    app.tab.doc.add_atom("C", app.tab.camera.center);
    app.tab.file_epoch += 1;
    app.sync_keyboard_drawing();
    let point = Point::new(400., 200.);
    let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(point));
    let _ = app.update(Message::Tool(Tool::Text));
    let _ = app.update(Message::InlineText(Inline::Begin(None, point)));
    assert!(app.tab.hover.is_none());
    let _ = app.update(Message::InlineText(Inline::ReplaceText(
        "Conditions".into(),
    )));
    let _ = app.update(Message::InlineText(Inline::Finish(true)));
    assert_eq!(app.tool, Tool::Select);
    assert_eq!(app.tab.doc.annotations.len(), 1);
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.tab.keyboard_drawing.marker_point(&app.tab.doc), None);
    let moved = point.offset(1., 0.);
    let _ = app.update(Message::Canvas(Edit::Hover(Some(moved))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(moved));
    assert_eq!(
        app.tab.keyboard_drawing.marker_point(&app.tab.doc),
        Some(moved)
    );
}

#[test]
fn group_keys_attach_at_toluene_para_ch_in_one_undo_step() {
    for (key, label, added) in [("N", "NO2", 3), ("M", "MgBr", 2), ("Z", "N3", 3)] {
        let mut app = app();
        let _ = app.context_key("3");
        let Target::Atom(ipso) = app.tab.keyboard_drawing.target() else {
            panic!("Benzene attachment target");
        };
        let origin = app.tab.doc.atom(ipso).unwrap().position;
        let para = app
            .tab
            .doc
            .atoms
            .iter()
            .max_by(|a, b| {
                a.position
                    .distance(origin)
                    .total_cmp(&b.position.distance(origin))
            })
            .unwrap()
            .id;
        let _ = app.context_key("1");
        assert_eq!(app.tab.doc.atoms.len(), 7);
        assert_eq!(app.tab.doc.bonds.len(), 7);
        let before = app.tab.doc.clone();
        let history = app.tab.history.undo_frames().len();
        let point = app.tab.doc.atom(para).unwrap().position;
        let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
        let _ = app.update(Message::ContextKey(key.into()));
        assert!(!app.error, "{key}: {}", app.status);
        assert_eq!(app.tab.doc.atoms.len(), 7 + added, "{key}");
        assert_eq!(app.tab.doc.bonds.len(), 7 + added, "{key}");
        let group = app.tab.doc.abbreviations.first().unwrap();
        assert_eq!(group.label, label);
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .any(|b| b.connects(para, group.anchor))
        );
        assert_eq!(app.tab.history.undo_frames().len(), history + 1, "{key}");
        let attached = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before, "{key}");
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, attached, "{key}");
    }
}

#[test]
fn f8_opt_out_survives_tool_changes_and_restores_classic_arrow_nudging() {
    use super::super::shortcuts::Action as Shortcut;
    let mut app = app();
    let _ = app.context_key("1");
    let endpoint = app.tab.selected[0];
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    let _ = app.update(Message::Tool(Tool::Text));
    let _ = app.update(Message::Tool(Tool::Lasso));
    assert!(!app.tab.keyboard_drawing.enabled());
    assert!(!app.keyboard_drawing_active());
    let before = app.tab.doc.atom(endpoint).unwrap().position;
    let _ = app.update(Message::Shortcut(Shortcut::Nudge(1., 0.)));
    assert_eq!(
        app.tab.doc.atom(endpoint).unwrap().position,
        before.offset(1., 0.)
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.atom(endpoint).unwrap().position, before);
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    assert_eq!(app.tool, Tool::Select);
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(endpoint));
    let graph = app.tab.doc.clone();
    let _ = app.update(Message::Shortcut(Shortcut::Nudge(-1., 0.)));
    assert!(matches!(
        app.tab.keyboard_drawing.target(),
        Target::Bond(_, _)
    ));
    assert_eq!(app.tab.doc, graph);
}

#[test]
fn drawing_tools_clear_hotspot_and_mark_then_selection_resumes_without_reenabling() {
    let mut app = app();
    let _ = app.context_key("1");
    let atom = app.tab.selected[0];
    for tool in [
        Tool::Text,
        Tool::Bond(1),
        Tool::StyledBond(reshiki::bonds::BondPreset::Double),
        Tool::Atom,
        Tool::Erase,
        Tool::Ring,
        Tool::Template,
        Tool::Arrow,
        Tool::Tilt,
        Tool::EditPoints,
        Tool::Wedge,
        Tool::Hash,
        Tool::Wavy,
        Tool::Chain(reshiki::chains::ChainMode::Straight),
        Tool::RingPreset(reshiki::rings::Preset::Benzene),
        Tool::Graphic(reshiki::graphics::GraphicKind::Ellipse),
    ] {
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(atom), &app.tab.doc);
        app.tab.keyboard_drawing.mark(atom);
        let _ = app.update(Message::Tool(tool));
        assert!(app.tab.keyboard_drawing.enabled(), "{tool:?}");
        assert!(!app.keyboard_drawing_active(), "{tool:?}");
        assert!(
            matches!(app.tab.keyboard_drawing.target(), Target::Blank(_)),
            "{tool:?}"
        );
        assert_eq!(app.tab.keyboard_drawing.marked(), None, "{tool:?}");
        assert_eq!(
            app.tab.keyboard_drawing.marker_point(&app.tab.doc),
            None,
            "{tool:?}"
        );
        let graph = app.tab.doc.clone();
        let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Left, false));
        assert_eq!(app.tab.doc, graph, "{tool:?}");
        app.tab.selected = vec![atom];
        let _ = app.update(Message::Tool(Tool::Select));
        assert!(app.keyboard_drawing_active(), "{tool:?}");
        assert_eq!(
            app.tab.keyboard_drawing.target(),
            Target::Atom(atom),
            "{tool:?}"
        );
    }
    for message in [
        Message::Element("O".into()),
        Message::Palette(super::super::palettes::Action::Ring(5, false)),
        Message::Labels(super::super::atom_labels::Action::PositionIndicators),
    ] {
        let _ = app.update(message);
        assert!(!app.keyboard_drawing_active());
        assert_eq!(app.tab.keyboard_drawing.marked(), None);
        assert!(matches!(
            app.tab.keyboard_drawing.target(),
            Target::Blank(_)
        ));
        app.tab.selected = vec![atom];
        let _ = app.update(Message::Tool(Tool::Lasso));
        assert!(app.keyboard_drawing_active());
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(atom));
    }
}

#[test]
fn nonselection_tools_use_ordinary_context_instead_of_suspended_hotspot() {
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.selected = vec![b];
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(a), &app.tab.doc);
    let _ = app.update(Message::Tool(Tool::Text));
    let _ = app.context_key("n");
    assert_eq!(app.tab.doc.atom(a).unwrap().element, "C");
    assert_eq!(app.tab.doc.atom(b).unwrap().element, "N");
    assert!(!app.keyboard_drawing_active());
    assert!(matches!(
        app.tab.keyboard_drawing.target(),
        Target::Blank(_)
    ));
    let _ = app.update(Message::Escape);
    assert_eq!(app.tool, Tool::Select);
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(b));
}

#[test]
fn unassigned_atom_and_bond_hotkeys_choose_tools_and_suspend_the_hotspot() {
    for bond_target in [false, true] {
        for (key, tool) in [
            ("t", Tool::Text),
            ("X", Tool::Chain(reshiki::chains::ChainMode::Straight)),
            ("T", Tool::Graphic(reshiki::graphics::GraphicKind::Brackets)),
            (
                "G",
                Tool::Graphic(reshiki::graphics::GraphicKind::Orbital(
                    reshiki::scientific::OrbitalKind::P,
                )),
            ),
        ] {
            let mut app = app();
            let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
            let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
            app.tab.doc.add_bond(a, b, 1, "plain");
            app.tab.selected = vec![a];
            let target = if bond_target {
                Target::Bond(a, b)
            } else {
                Target::Atom(a)
            };
            app.tab.keyboard_drawing.set_target(target, &app.tab.doc);
            app.tab.keyboard_drawing.mark(a);
            let drawing = app.tab.doc.clone();
            let _ = app.context_key(key);
            assert_eq!(app.tool, tool, "{target:?}: {key}");
            assert!(app.tab.keyboard_drawing.enabled(), "{target:?}: {key}");
            assert!(!app.keyboard_drawing_active(), "{target:?}: {key}");
            assert!(
                matches!(app.tab.keyboard_drawing.target(), Target::Blank(_)),
                "{target:?}: {key}"
            );
            assert_eq!(app.tab.keyboard_drawing.marked(), None, "{target:?}: {key}");
            assert_eq!(
                app.tab.keyboard_drawing.marker_point(&app.tab.doc),
                None,
                "{target:?}: {key}"
            );
            assert_eq!(app.tab.doc, drawing, "{target:?}: {key}");
            assert!(!app.tab.history.can_undo(), "{target:?}: {key}");
        }
    }
}

#[test]
fn contextual_chemistry_keeps_priority_over_tool_aliases() {
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(a), &app.tab.doc);
    let _ = app.context_key("b");
    assert_eq!(
        app.tool,
        Tool::Select,
        "Atom b replaces with Br instead of choosing the Bond tool"
    );
    assert_eq!(app.tab.doc.atom(a).unwrap().element, "Br");
    assert!(app.keyboard_drawing_active());
    let _ = app.update(Message::Undo);
    app.tab
        .keyboard_drawing
        .set_target(Target::Bond(a, b), &app.tab.doc);
    let _ = app.context_key("b");
    assert_eq!(
        app.tool,
        Tool::Select,
        "Bond b applies Bold instead of choosing the Bond tool"
    );
    assert_eq!(
        reshiki::bonds::BondPreset::of(&app.tab.doc.bonds[0]),
        Some(reshiki::bonds::BondPreset::Bold)
    );
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Bond(a, b));
    assert!(app.keyboard_drawing_active());
}

#[test]
fn escape_returns_to_selection_without_opting_out() {
    let mut app = app();
    let _ = app.context_key("n");
    let graph = app.tab.doc.clone();
    let _ = app.update(Message::Escape);
    assert!(app.tab.keyboard_drawing.enabled());
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.tab.doc, graph);
    let _ = app.update(Message::Tool(Tool::Bond(1)));
    assert!(!app.keyboard_drawing_active());
    let _ = app.update(Message::Escape);
    assert_eq!(app.tool, Tool::Select);
    assert!(app.keyboard_drawing_active());
    let _ = app.update(Message::KeyboardDrawing(Action::Toggle));
    let _ = app.update(Message::Escape);
    assert!(!app.tab.keyboard_drawing.enabled());
    assert_eq!(app.tab.doc, graph);
}

#[test]
fn mouse_motion_and_click_transfer_hotspot_but_keyboard_selection_does_not() {
    use super::super::shortcuts::Action as Shortcut;
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let pointer = app.tab.doc.atom(a).unwrap().position;
    let _ = app.update(Message::Canvas(Edit::Hover(Some(pointer))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(a));
    let graph = app.tab.doc.clone();
    let _ = app.update(Message::Shortcut(Shortcut::Nudge(1., 0.)));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Bond(a, b));
    let _ = app.update(Message::Canvas(Edit::Hover(Some(pointer))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Bond(a, b));
    let _ = app.context_key("g");
    assert_eq!(app.tab.selected, vec![a, b]);
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Bond(a, b));
    assert_eq!(app.tab.doc, graph);
    let _ = app.update(Message::Canvas(Edit::Select(vec![a])));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(a));
    let _ = app.update(Message::Shortcut(Shortcut::Nudge(10., 0.)));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(b));
    let _ = app.update(Message::Canvas(Edit::Hover(Some(pointer.offset(0.5, 0.)))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(a));
    let blank = Point::new(-200., -200.);
    let _ = app.update(Message::Canvas(Edit::Hover(Some(blank))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(blank));
    let _ = app.update(Message::Canvas(Edit::Hover(None)));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(blank));
    let _ = app.context_key("o");
    let Target::Atom(oxygen) = app.tab.keyboard_drawing.target() else {
        panic!("Blank pointer seed");
    };
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().position, blank);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().element, "O");
    assert_eq!(app.tab.doc.bonds, graph.bonds);
}

#[test]
fn exact_pointer_selection_targets_bond_and_blank_after_gesture_clears_hover() {
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    let c = app.tab.doc.add_atom("C", Point::new(84., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.add_bond(b, c, 1, "plain");
    let _ = app.update(Message::Canvas(Edit::Hover(None)));
    let bond = Point::new(21., 0.);
    let _ = app.update(Message::Canvas(Edit::SelectAt(vec![a, b, c], bond)));
    assert_eq!(app.tab.selected, vec![a, b, c]);
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Bond(a, b));
    let _ = app.context_key("2");
    assert_eq!(app.tab.doc.bonds[0].order, 2);
    assert_eq!(app.tab.doc.bonds[1].order, 1);
    let blank = Point::new(-120., 73.);
    let _ = app.update(Message::Canvas(Edit::Hover(None)));
    let _ = app.update(Message::Canvas(Edit::SelectAt(vec![], blank)));
    assert!(app.tab.selected.is_empty());
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(blank));
    let _ = app.context_key("n");
    let Target::Atom(nitrogen) = app.tab.keyboard_drawing.target() else {
        panic!("Click seed");
    };
    assert_eq!(app.tab.doc.atom(nitrogen).unwrap().position, blank);
    assert_eq!(app.tab.doc.atom(nitrogen).unwrap().element, "N");
}

#[test]
fn clicking_a_shown_crystal_keeps_the_hotspot_at_the_pointer() {
    use reshiki::models3d::{self, Display};
    for display in [Display::Both, Display::ThreeD] {
        let mut app = app();
        app.tab.doc = reshiki::crystal::read(
            "cif",
            include_str!("../../../tests/fixtures/crystal/nacl.cif"),
        )
        .unwrap()
        .0;
        models3d::set_display(&mut app.tab.doc, 0, display);
        let model = &app.tab.doc.models[0];
        let ids = model.linked_ids(&app.tab.doc);
        let point = models3d::frame_origin(&app.tab.doc, model).unwrap();
        assert_eq!(app.keyboard_target_at(point), Target::Blank(point));
        let _ = app.update(Message::Canvas(Edit::SelectAt(ids.clone(), point)));
        assert_eq!(app.tab.selected, ids);
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(point));
        assert!(app.tab.keyboard_drawing.camera_pointer(point));
    }
}

#[test]
fn blank_pointer_selection_keeps_the_ordinary_2d_atom_fallback() {
    let mut app = app();
    let atom = app.tab.doc.add_atom("Na", Point::default());
    let point = Point::new(200., 100.);
    let _ = app.update(Message::Canvas(Edit::SelectAt(vec![atom], point)));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(atom));
}

#[test]
fn model_drag_releases_return_the_hotspot_to_the_pointer_after_recording() {
    use crate::canvas::{MoleculeCanvas, PreviewStyles, State};
    use iced::{Event, Rectangle, Size, mouse, widget::canvas::Program};
    use reshiki::models3d::{self, Display};

    for display in [Display::Both, Display::ThreeD] {
        for gesture in ["turn", "move", "resize"] {
            let mut app = app();
            app.tab.doc = reshiki::crystal::read(
                "cif",
                include_str!("../../../tests/fixtures/crystal/nacl.cif"),
            )
            .unwrap()
            .0;
            models3d::set_display(&mut app.tab.doc, 0, display);
            let model = &app.tab.doc.models[0];
            app.tab.selected = model.linked_ids(&app.tab.doc);
            let (lo, hi) = models3d::frame(&app.tab.doc, model).unwrap();
            let center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
            let (selection_lo, selection_hi) = if display == Display::Both {
                let _ = app.update(Message::Canvas(Edit::SelectModelView(app.tab.selected[0])));
                (lo, hi)
            } else {
                reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap()
            };
            app.tab.camera.center = center;
            app.tab.camera.zoom = 1.;
            let from = match gesture {
                "turn" => center,
                "move" => Point::new(selection_hi.x + 12., (selection_lo.y + selection_hi.y) / 2.),
                "resize" => selection_hi.offset(12., 12.),
                _ => unreachable!(),
            };
            let point = from.offset(30., 20.);
            let _ = app.update(Message::Canvas(Edit::Hover(Some(from))));
            if display == Display::Both {
                assert!(!app.keyboard_drawing_active());
                assert!(!app.tab.keyboard_drawing.camera_pointer(from));
            } else {
                assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(from));
                assert!(app.tab.keyboard_drawing.camera_pointer(from));
            }
            let before = app.tab.doc.clone();
            let history = app.tab.history.undo_frames().len();
            let edits: Vec<_> = {
                let camera = app.tab.camera;
                let bounds = Rectangle::with_size(Size::new(800., 600.));
                let mut canvas = MoleculeCanvas::preview(
                    &app.tab.doc,
                    &app.tab.selected,
                    camera,
                    PreviewStyles {
                        bond_drawing: app.tab.bond_drawing,
                        chain_drawing: app.tab.chain_drawing,
                        arrow_preset: app.tab.arrow_style,
                        arrow_style: &app.tab.arrows.style,
                        orbital_phase: app.tab.orbital_phase,
                        graphic_style: &app.tab.graphic_style,
                        bracket_sides: app.tab.bracket_sides,
                    },
                );
                canvas.selected_model_view = app.selected_model_view();
                canvas.keyboard_target = app.keyboard_drawing_active().then_some(from);
                let mut state = State::default();
                [
                    mouse::Event::CursorMoved {
                        position: camera.screen(from, bounds),
                    },
                    mouse::Event::ButtonPressed(mouse::Button::Left),
                    mouse::Event::CursorMoved {
                        position: camera.screen(point, bounds),
                    },
                    mouse::Event::ButtonReleased(mouse::Button::Left),
                ]
                .into_iter()
                .filter_map(|event| {
                    canvas
                        .update(
                            &mut state,
                            &Event::Mouse(event),
                            bounds,
                            mouse::Cursor::Unavailable,
                        )
                        .and_then(|action| action.into_inner().0)
                })
                .collect()
            };
            let (edit, release) = match (display, edits.last()) {
                (Display::Both, Some(edit)) => (edit, point),
                (Display::ThreeD, Some(Edit::Release(edit, release))) => (edit.as_ref(), *release),
                _ => panic!("{display:?} {gesture}: {edits:?}"),
            };
            assert!(release.distance(point) < 1e-4);
            assert!(matches!(
                (gesture, edit),
                ("turn", Edit::ModelView { .. })
                    | ("move", Edit::Move(..))
                    | ("move", Edit::MoveModelView(..))
                    | ("resize", Edit::ResizeModels { .. })
            ));
            for edit in edits {
                let _ = app.update(Message::Canvas(edit));
            }
            assert!(!app.error, "{}", app.status);
            assert_ne!(app.tab.doc, before, "{display:?} {gesture}");
            assert_eq!(app.tab.history.undo_frames().len(), history + 1);
            if display == Display::Both {
                assert!(!app.keyboard_drawing_active());
                assert!(!app.tab.keyboard_drawing.camera_pointer(release));
                assert_eq!(app.tab.doc.atoms, before.atoms);
                assert_eq!(app.tab.doc.bonds, before.bonds);
            } else {
                assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(release));
                assert!(app.tab.keyboard_drawing.camera_pointer(release));
            }
        }
    }
}

#[test]
fn blank_hotspot_preserves_selected_aromatic_display_action_and_atom_hotspot_attaches() {
    let mut app = app();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., true);
    app.tab.selected = app.tab.doc.all_ids();
    let ring = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(400., 400.)))));
    assert!(matches!(
        app.tab.keyboard_drawing.target(),
        Target::Blank(_)
    ));
    let task = app.context_key("a");
    assert!(
        task.units() > 0,
        "Use the existing aromatic display chemistry job"
    );
    assert!(app.tab.busy);
    assert_eq!(app.tab.doc, ring, "No unrelated ring is seeded");

    let (mut explicit, _) = App::new();
    explicit.tab.busy = false;
    explicit.tab.doc = ring;
    explicit.tab.selected = explicit.tab.doc.all_ids();
    let anchor = explicit.tab.doc.add_atom("C", Point::new(300., 0.));
    explicit
        .tab
        .keyboard_drawing
        .set_target(Target::Atom(anchor), &explicit.tab.doc);
    let before_atoms = explicit.tab.doc.atoms.len();
    let task = explicit.context_key("a");
    assert_eq!(task.units(), 0);
    assert!(!explicit.tab.busy);
    assert!(!explicit.error, "{}", explicit.status);
    assert!(explicit.tab.doc.atoms.len() > before_atoms);
    assert_eq!(explicit.tab.keyboard_drawing.target(), Target::Atom(anchor));
}

#[test]
fn stationary_hover_cannot_steal_the_hotspot_and_arrows_return_for_branching() {
    let mut app = app();
    let _ = app.context_key("1");
    let Target::Atom(end) = app.tab.keyboard_drawing.target() else {
        panic!("Endpoint");
    };
    let first_bond = app.tab.doc.bonds[0].clone();
    let start = if first_bond.a == end {
        first_bond.b
    } else {
        first_bond.a
    };
    let unrelated = app.tab.doc.add_atom("O", Point::new(500., 500.));
    let pointer = app.tab.doc.atom(start).unwrap().position;
    app.edit(Edit::Hover(Some(pointer)));
    let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Right, true));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(end));
    app.edit(Edit::Hover(Some(pointer)));
    let _ = app.context_key("n");
    assert_eq!(app.tab.doc.atom(end).unwrap().element, "N");
    assert_eq!(app.tab.doc.atom(unrelated).unwrap().element, "O");
    let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Left, false));
    assert!(matches!(
        app.tab.keyboard_drawing.target(),
        Target::Bond(_, _)
    ));
    let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Left, false));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(start));
    let _ = app.context_key(",");
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(start));
    assert_eq!(
        app.tab
            .doc
            .bonds
            .iter()
            .filter(|bond| bond.a == start || bond.b == start)
            .count(),
        2
    );
}

#[test]
fn rings_keep_the_attachment_target_and_bond_targets_fuse_without_mouse() {
    let mut app = app();
    let _ = app.context_key("3");
    let Target::Atom(atom) = app.tab.keyboard_drawing.target() else {
        panic!("Ring attachment");
    };
    assert_eq!(app.tab.doc.atoms.len(), 6);
    assert_eq!(app.tab.selected.len(), 6);
    let ring = app.tab.doc.clone();
    let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Left, false));
    let target = app.tab.keyboard_drawing.target();
    assert!(matches!(target, Target::Bond(_, _)));
    let _ = app.context_key("6");
    assert_eq!(app.tab.doc.atoms.len(), 10);
    assert_eq!(app.tab.keyboard_drawing.target(), target);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, ring);
    assert_eq!(app.tab.keyboard_drawing.target(), target);
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(atom), &app.tab.doc);
    let _ = app.context_key("Enter");
    assert!(
        app.tab.atom_text.is_some(),
        "Whole-ring selection must not contract the ring"
    );
}

#[test]
fn ring_closure_is_atomic_and_rejects_full_valence() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(42., 0.));
    let c = doc.add_atom("C", Point::new(21., 36.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let before = doc.clone();
    let closed = connect_atoms(&doc, a, c).unwrap();
    assert_eq!(closed.atoms, before.atoms);
    assert_eq!(closed.bonds.len(), 3);
    assert!(connect_atoms(&closed, a, c).is_err());
    doc.atom_mut(a).unwrap().element = "F".into();
    assert!(connect_atoms(&doc, a, c).is_err());
    assert_eq!(doc.bonds.len(), 2);
}

#[test]
fn mark_connect_and_undo_restore_graph_and_marked_target() {
    let mut app = app();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    let c = app.tab.doc.add_atom("C", Point::new(21., 36.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.add_bond(b, c, 1, "plain");
    let before = app.tab.doc.clone();
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(a), &app.tab.doc);
    let _ = app.context_key("[");
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(c), &app.tab.doc);
    let _ = app.context_key("]");
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert_eq!(app.tab.doc.bonds.len(), 3);
    assert_eq!(app.tab.keyboard_drawing.marked(), None);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(c));
    assert_eq!(app.tab.keyboard_drawing.marked(), Some(a));
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.bonds.len(), 3);
    assert_eq!(app.tab.keyboard_drawing.marked(), None);
}

#[test]
fn unsupported_blank_key_and_modal_draft_leave_drawing_and_history_unchanged() {
    let mut app = app();
    let before = app.tab.doc.clone();
    let _ = app.context_key("t");
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    assert_eq!(app.tool, Tool::Text);
    assert!(!app.keyboard_drawing_active());
    let _ = app.update(Message::Tool(Tool::Select));
    let _ = app.context_key("n");
    let Target::Atom(id) = app.tab.keyboard_drawing.target() else {
        panic!("Active atom");
    };
    let _ = app.context_key("Enter");
    let before = app.tab.doc.clone();
    let target = app.tab.keyboard_drawing.target();
    let _ = app.context_key("1");
    let _ = app.keyboard_drawing_action(Action::Navigate(Direction::Right, false));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.keyboard_drawing.target(), target);
    assert!(app.tab.atom_text.is_some());
    let _ = app.update(Message::AtomText(super::super::atom_text::Action::Cancel));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(id));
}

#[test]
fn ignored_key_dispatcher_keeps_modifier_commands_and_default_nudge() {
    use iced::keyboard::{Key, Modifiers, key::Named};
    let raw = Key::Named(Named::F8);
    assert!(matches!(
        super::super::shortcuts::key_message(&raw, &raw, Modifiers::empty()),
        Some(Message::KeyboardDrawing(Action::Toggle))
    ));
    assert!(super::super::shortcuts::key_message(&raw, &raw, Modifiers::ALT).is_none());
    let mut app = app();
    let _ = app.context_key("1");
    let before = app.tab.doc.clone();
    let active = app.tab.keyboard_drawing.target();
    let left = Key::Named(Named::ArrowLeft);
    let message = super::super::shortcuts::key_message(&left, &left, Modifiers::empty()).unwrap();
    let _ = app.update(message);
    assert_ne!(app.tab.keyboard_drawing.target(), active);
    assert_eq!(app.tab.doc, before);
    let _ = app.keyboard_drawing_action(Action::Leave);
    app.tab.selected = app.tab.doc.all_ids();
    let message = super::super::shortcuts::key_message(&left, &left, Modifiers::empty()).unwrap();
    let _ = app.update(message);
    assert_ne!(app.tab.doc, before);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let command = Modifiers::COMMAND;
    let right = Key::Named(Named::ArrowRight);
    assert!(matches!(
        super::super::shortcuts::key_message(&right, &right, command | Modifiers::SHIFT),
        Some(Message::Shortcut(
            super::super::shortcuts::Action::ReactionCopy
        ))
    ));
    assert!(matches!(
        super::super::shortcuts::key_message(&left, &left, Modifiers::ALT | Modifiers::SHIFT),
        Some(Message::Transform(reshiki::editing::Transform::TiltY(_)))
    ));
}

#[tokio::test]
#[ignore = "Opt-in real renderer semantics and compact keyboard bar check"]
async fn keyboard_bar_publishes_native_actions_and_fits_compact_canvas() {
    use iced::advanced::{
        layout,
        renderer::Headless,
        widget::{Operation, Tree, operation},
    };
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    use iced::widget::{Space, column};
    use iced::{Element, Event, Length, Rectangle, Size, mouse};
    use reshiki::accessibility::{
        Activate, Collect, Node, Role, Snapshot,
        tree::{NativeTree, Request},
    };

    fn view(app: &App) -> Element<'_, Message> {
        reshiki::accessibility::focus_scope(
            app.with_context_menu(
                column![app.context_bar(), Space::new().height(Length::Fill)]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            ),
        )
    }

    struct BarUi {
        renderer: iced::Renderer,
        cache: iced_runtime::user_interface::Cache,
        size: Size,
    }
    impl BarUi {
        async fn new(width: f32) -> Self {
            Self {
                renderer: <iced::Renderer as Headless>::new(
                    iced::Font::with_name(reshiki::style::ui_font_family()),
                    iced::Pixels(16.),
                    None,
                )
                .await
                .unwrap(),
                cache: iced_runtime::user_interface::Cache::new(),
                size: Size::new(width, 512.),
            }
        }

        fn operate<T: 'static>(&mut self, app: &App, operation: &mut dyn Operation<T>) {
            let mut ui = iced_runtime::UserInterface::build(
                view(app),
                self.size,
                std::mem::take(&mut self.cache),
                &mut self.renderer,
            );
            ui.operate(&self.renderer, &mut operation::black_box(operation));
            self.cache = ui.into_cache();
        }

        fn snapshot(&mut self, app: &App) -> Snapshot {
            let mut collect = Collect::new(Rectangle::with_size(self.size));
            self.operate(app, &mut collect);
            let snapshot = collect.snapshot().clone();
            assert!(snapshot.duplicate_ids.is_empty());
            snapshot
        }

        fn activate(&mut self, app: &App, id: &str) -> Option<Message> {
            let mut activate = Activate::<Message>::new(id);
            self.operate(app, &mut activate);
            match activate.finish() {
                operation::Outcome::Some(message) => Some(message),
                operation::Outcome::None => None,
                _ => panic!("{id}: activation must produce one current action"),
            }
        }

        fn event(&mut self, app: &App, named: Named) -> (iced::event::Status, Vec<Message>) {
            let event = Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(named),
                modified_key: Key::Named(named),
                physical_key: Physical::Code(if named == Named::Tab {
                    Code::Tab
                } else {
                    Code::Enter
                }),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            });
            let mut ui = iced_runtime::UserInterface::build(
                view(app),
                self.size,
                std::mem::take(&mut self.cache),
                &mut self.renderer,
            );
            let mut messages = Vec::new();
            let (_, statuses) = ui.update(
                &[event],
                mouse::Cursor::Unavailable,
                &mut self.renderer,
                &mut iced::advanced::clipboard::Null,
                &mut messages,
            );
            self.cache = ui.into_cache();
            (statuses[0], messages)
        }

        fn row(&mut self, app: &App) -> Snapshot {
            assert!(app.context_menu.is_none());
            let mut bar = app.context_bar();
            let mut tree = Tree::new(bar.as_widget());
            let node = bar.as_widget_mut().layout(
                &mut tree,
                &self.renderer,
                &layout::Limits::new(Size::ZERO, self.size),
            );
            assert!(
                (node.size().height - 46.).abs() < 0.01,
                "{} px: one 46px context row, got {:?}",
                self.size.width,
                node.size()
            );
            let snapshot = self.snapshot(app);
            let indicator = snapshot
                .nodes
                .iter()
                .find(|node| node.id == "keyboard-done")
                .unwrap();
            let active = app.tab.keyboard_drawing.active_label(&app.tab.doc);
            assert_eq!(indicator.role, Role::ToggleButton);
            assert_eq!(indicator.checked, Some(true));
            assert_eq!(indicator.value.as_deref(), Some(active.as_str()));
            assert!(indicator.name.contains(&active));
            if let Some(marked) = app.tab.keyboard_drawing.marked() {
                assert!(indicator.name.contains(&format!("Marked atom {marked}")));
            }
            // Text formatting scrolls within its own part of the context bar.
            let keyboard_row: Vec<_> = snapshot
                .nodes
                .iter()
                .filter(|node| node.id.starts_with("keyboard-") || node.id.starts_with("context-"))
                .collect();
            for (index, control) in keyboard_row.iter().enumerate() {
                assert_visible(control, self.size);
                assert!(
                    control.bounds.y >= 0. && control.bounds.y + control.bounds.height <= 46.01,
                    "{} leaves the single row: {control:?}",
                    control.id
                );
                assert!(
                    (control.bounds.center_y() - 23.).abs() < 0.5,
                    "{} wraps onto another line: {control:?}",
                    control.id
                );
                for other in keyboard_row.iter().skip(index + 1) {
                    assert!(
                        control.bounds.intersection(&other.bounds).is_none(),
                        "{} overlaps {}",
                        control.id,
                        other.id
                    );
                }
            }
            snapshot
        }

        fn expose(&mut self, app: &mut App, id: &str) -> bool {
            if app.context_menu.is_some() {
                let _ = app.update(Message::ContextMenu(
                    super::super::context_menu::Action::Close,
                ));
            }
            let snapshot = self.snapshot(app);
            if snapshot.nodes.iter().any(|node| node.id == id) {
                return false;
            }
            let more = self
                .activate(app, "context-overflow")
                .expect("Folded keyboard control has a real More anchor");
            assert!(matches!(
                more,
                Message::ContextMenu(super::super::context_menu::Action::Open(
                    super::super::context_menu::Page::More(_),
                    _
                ))
            ));
            let _ = app.update(more);
            assert!(app.context_menu.is_some());
            let popup = self.snapshot(app);
            assert!(
                popup.nodes.iter().any(|node| node.id == id),
                "{id} missing from actual More popup: {popup:?}"
            );
            true
        }

        fn control(
            &mut self,
            app: &mut App,
            id: &str,
            enabled: bool,
            hint: Option<&str>,
        ) -> (bool, Option<Message>) {
            let folded = self.expose(app, id);
            let snapshot = self.snapshot(app);
            let control = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
            assert_eq!(
                control.role,
                if id == "keyboard-done" {
                    Role::ToggleButton
                } else {
                    Role::Button
                }
            );
            assert_eq!(control.enabled, enabled, "{id}: {control:?}");
            if let Some(hint) = hint {
                assert_eq!(
                    control.name, hint,
                    "{id}: inline and folded controls keep the same state-specific explanation"
                );
            }
            assert_visible(control, self.size);
            let mut native = NativeTree::default();
            let native_tree = native
                .update(&snapshot, "ReShiki", Rectangle::with_size(self.size), 2.)
                .unwrap();
            let native_id = native_tree
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(id))
                .unwrap()
                .0;
            assert_eq!(
                native.resolve(&accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: native_id,
                    data: None,
                }),
                enabled.then(|| Request::Activate(id.into()))
            );
            let message = self.activate(app, id);
            if enabled {
                match (&message, id, folded) {
                    (Some(Message::KeyboardDrawing(Action::Mark)), "keyboard-mark", false)
                    | (
                        Some(Message::KeyboardDrawing(Action::Connect)),
                        "keyboard-connect",
                        false,
                    )
                    | (Some(Message::KeyboardDrawing(Action::Leave)), "keyboard-done", false)
                    | (
                        Some(Message::ContextMenu(super::super::context_menu::Action::Activate(
                            _,
                            _,
                        ))),
                        "keyboard-mark" | "keyboard-connect",
                        true,
                    ) => {}
                    _ => panic!("{id}: wrong live dispatch: {message:?}"),
                }
            } else {
                assert!(
                    message.is_none(),
                    "{id}: a disabled native control must publish no action"
                );
            }
            (folded, message)
        }

        fn tab_enter(&mut self, app: &mut App, id: &str) -> Message {
            self.expose(app, id);
            let count = self.snapshot(app).nodes.len();
            for _ in 0..=count {
                let (status, messages) = self.event(app, Named::Tab);
                assert_eq!(status, iced::event::Status::Captured);
                assert!(
                    messages.is_empty(),
                    "Tab only changes real focus: {messages:?}"
                );
                let snapshot = self.snapshot(app);
                if snapshot
                    .nodes
                    .iter()
                    .any(|node| node.id == id && node.focused)
                {
                    let (status, mut messages) = self.event(app, Named::Enter);
                    assert_eq!(status, iced::event::Status::Captured);
                    assert_eq!(
                        messages.len(),
                        1,
                        "Enter dispatches exactly one current action: {messages:?}"
                    );
                    return messages.remove(0);
                }
            }
            panic!("Tab cannot reach the enabled {id}");
        }
    }

    fn assert_visible(control: &Node, size: Size) {
        let visible = control
            .visible_bounds
            .expect("Current control must be visible");
        assert!(
            (visible.width - control.bounds.width).abs() < 0.5
                && (visible.height - control.bounds.height).abs() < 0.5,
            "{} clips at {} px: {control:?}",
            control.id,
            size.width
        );
        let viewport = Rectangle::with_size(size);
        assert!(
            viewport.contains(control.bounds.position())
                && viewport.contains(iced::Point::new(
                    control.bounds.x + control.bounds.width,
                    control.bounds.y + control.bounds.height
                )),
            "{} leaves the viewport: {control:?}",
            control.id
        );
    }

    fn triangle() -> (App, u64, u64, u64) {
        let mut app = app();
        let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
        let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
        let c = app.tab.doc.add_atom("C", Point::new(21., 36.));
        app.tab.doc.add_bond(a, b, 1, "plain");
        app.tab.doc.add_bond(b, c, 1, "plain");
        app.tab.selected = vec![a];
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(a), &app.tab.doc);
        (app, a, b, c)
    }

    for width in [400., 636., 884.] {
        let mut ui = BarUi::new(width).await;
        for state in [
            "blank",
            "atom",
            "bond",
            "marked same",
            "marked bond",
            "marked different",
            "marked metal",
            "long label",
        ] {
            let (mut app, a, b, c) = triangle();
            match state {
                "blank" => {
                    app.tab.doc = Document::default();
                    app.tab.selected.clear();
                    app.tab
                        .keyboard_drawing
                        .set_target(Target::Blank(app.tab.camera.center), &app.tab.doc);
                }
                "bond" | "marked bond" => {
                    app.tab.selected = vec![a, b];
                    app.tab
                        .keyboard_drawing
                        .set_target(Target::Bond(a, b), &app.tab.doc);
                    if state == "marked bond" {
                        app.tab.keyboard_drawing.mark(a);
                    }
                }
                "marked same" => app.tab.keyboard_drawing.mark(a),
                "marked different" => {
                    app.tab.selected = vec![c];
                    app.tab
                        .keyboard_drawing
                        .set_target(Target::Atom(c), &app.tab.doc);
                    app.tab.keyboard_drawing.mark(a);
                }
                "marked metal" => {
                    app.tab.doc.atom_mut(a).unwrap().element = "N".into();
                    app.tab.doc.atom_mut(c).unwrap().element = "Co".into();
                    app.tab
                        .keyboard_drawing
                        .set_target(Target::Atom(c), &app.tab.doc);
                    app.tab.keyboard_drawing.mark(a);
                }
                "long label" => {
                    let label = "W".repeat(32);
                    app.tab
                        .doc
                        .abbreviations
                        .push(reshiki::abbreviations::Abbreviation {
                            exit: None,
                            label_style: None,
                            label_color_override: false,
                            highlight: None,
                            highlight_style: None,
                            label,
                            reverse_label: String::new(),
                            anchor: b,
                            members: vec![a, b],
                            alignment: Default::default(),
                        });
                    app.tab.doc.validate().unwrap();
                    app.tab.selected = vec![a, b];
                    app.tab
                        .keyboard_drawing
                        .set_target(Target::Atom(b), &app.tab.doc);
                    app.tab.keyboard_drawing.mark(b);
                }
                _ => {}
            }
            let drawing = app.tab.doc.clone();
            let target = app.tab.keyboard_drawing.target();
            let marked = app.tab.keyboard_drawing.marked();
            let row = ui.row(&app);
            if state == "marked metal" && width >= 636. {
                let coordinate = row
                    .nodes
                    .iter()
                    .find(|node| node.id == "keyboard-coordinate");
                assert!(
                    coordinate.is_some_and(|node| node.enabled),
                    "{width}: Coordinate"
                );
                assert!(matches!(
                    ui.activate(&app, "keyboard-coordinate"),
                    Some(Message::KeyboardDrawing(Action::Coordinate))
                ));
            }
            if state == "long label" {
                assert!(
                    row.nodes
                        .iter()
                        .find(|node| node.id == "keyboard-done")
                        .unwrap()
                        .value
                        .as_ref()
                        .unwrap()
                        .contains(&"W".repeat(32)),
                    "Full long label remains in native value despite compact visible summary"
                );
            }
            let commands = app.context_commands();
            // Mark and Connect share the same spot. Connect needs a different atom to run.
            for (id, shown, enabled) in [
                (
                    "keyboard-mark",
                    marked.is_none() && matches!(target, Target::Atom(_)),
                    marked.is_none() && matches!(target, Target::Atom(_)),
                ),
                (
                    "keyboard-connect",
                    marked.is_some(),
                    matches!(target, Target::Atom(atom) if marked.is_some_and(|other| other != atom)),
                ),
            ] {
                let command = commands.iter().find(|command| {
                    super::super::workspace::keyboard_control_id(&command.message) == Some(id)
                });
                assert_eq!(command.is_some(), shown, "{state}: {id}");
                let Some(command) = command else {
                    assert!(ui.snapshot(&app).nodes.iter().all(|node| node.id != id));
                    continue;
                };
                assert_eq!(command.enabled, enabled, "{state}: {id}");
                let (folded, _) = ui.control(&mut app, id, enabled, Some(command.menu));
                if width >= 636. && state != "marked metal" {
                    assert!(!folded, "{width}/{state}: {id} must be visible");
                }
            }
            let _ = ui.control(&mut app, "keyboard-done", true, None);
            let _ = app.update(Message::ContextMenu(
                super::super::context_menu::Action::Close,
            ));
            assert_eq!(
                app.tab.doc, drawing,
                "{width}/{state}: inspecting native actions does not edit the drawing"
            );
            assert_eq!(app.tab.keyboard_drawing.target(), target);
            assert_eq!(app.tab.keyboard_drawing.marked(), marked);
        }

        for keyboard in [false, true] {
            let (mut app, a, _, c) = triangle();
            let before = app.tab.doc.clone();
            let mark = if keyboard {
                ui.tab_enter(&mut app, "keyboard-mark")
            } else {
                ui.control(&mut app, "keyboard-mark", true, None).1.unwrap()
            };
            let _ = app.update(mark);
            assert_eq!(app.tab.keyboard_drawing.marked(), Some(a));
            assert_eq!(app.tab.doc, before);
            assert!(app.context_menu.is_none());
            app.tab.selected = vec![c];
            app.tab
                .keyboard_drawing
                .set_target(Target::Atom(c), &app.tab.doc);
            let connect = if keyboard {
                ui.tab_enter(&mut app, "keyboard-connect")
            } else {
                ui.control(&mut app, "keyboard-connect", true, None)
                    .1
                    .unwrap()
            };
            let _ = app.update(connect);
            assert_eq!(app.tab.doc.atoms.len(), 3);
            assert_eq!(app.tab.doc.bonds.len(), 3);
            assert_eq!(app.tab.keyboard_drawing.marked(), None);
            assert!(app.context_menu.is_none());
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
            assert_eq!(app.tab.keyboard_drawing.marked(), Some(a));
            let _ = app.update(Message::Redo);
            assert_eq!(app.tab.doc.bonds.len(), 3);
            assert_eq!(app.tab.keyboard_drawing.marked(), None);
            let done = if keyboard {
                ui.tab_enter(&mut app, "keyboard-done")
            } else {
                ui.control(&mut app, "keyboard-done", true, None).1.unwrap()
            };
            let _ = app.update(done);
            assert!(!app.tab.keyboard_drawing.enabled());
            assert_eq!(app.tab.doc.bonds.len(), 3);
        }
    }
}

#[test]
fn marked_coordination_is_explicit_and_preserves_ordinary_connect_checks() {
    let mut app = app();
    let co = app.tab.doc.add_atom("Co", Point::default());
    app.tab.doc.atom_mut(co).unwrap().charge = 3;
    let donor = app.tab.doc.add_atom("N", Point::new(40., 0.));
    app.tab.doc.atom_mut(donor).unwrap().explicit_h = 2;
    let c = app.tab.doc.add_atom("C", Point::new(80., 0.));
    app.tab.doc.add_bond(donor, c, 1, "plain");
    app.tab.doc.atom_mut(donor).unwrap().label_h = 2;
    app.tab.doc.atom_mut(c).unwrap().label_h = 3;
    let original = app.tab.doc.clone();
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(donor), &app.tab.doc);
    let _ = app.keyboard_drawing_action(Action::Mark);
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(co), &app.tab.doc);
    let _ = app.keyboard_drawing_action(Action::Connect);
    assert!(app.error);
    assert_eq!(app.tab.doc, original);
    let commands = app.context_commands();
    let command = commands
        .first()
        .filter(|command| {
            matches!(
                command.message,
                Message::KeyboardDrawing(Action::Coordinate)
            )
        })
        .expect("Coordinate must be the next command for a marked donor and metal target");
    assert!(command.enabled);
    let _ = app.update(command.message.clone());
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    assert!(
        app.tab
            .doc
            .bonds
            .iter()
            .any(|b| (b.a, b.b, b.order) == (donor, co, 5))
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn marked_coordination_draws_the_preferred_dative_style() {
    for (arrows, display) in [(false, "solid"), (true, "plain")] {
        let mut app = app();
        app.appearance.dative_arrows = arrows;
        let metal = app.tab.doc.add_atom("Co", Point::default());
        app.tab.doc.atom_mut(metal).unwrap().charge = 3;
        let donor = app.tab.doc.add_atom("N", Point::new(40., 0.));
        app.tab.doc.atom_mut(donor).unwrap().explicit_h = 3;
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(donor), &app.tab.doc);
        let _ = app.keyboard_drawing_action(Action::Mark);
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(metal), &app.tab.doc);
        let _ = app.keyboard_context_key("}");
        assert!(!app.error, "{}", app.status);
        let (_, contact) = app.tab.doc.bond_between(donor, metal).unwrap();
        assert_eq!((contact.order, contact.display.as_str()), (5, display));
    }
}

#[test]
fn repeated_marked_coordination_reports_duplicate_without_another_history_frame() {
    let mut app = app();
    let metal = app.tab.doc.add_atom("Co", Point::default());
    app.tab.doc.atom_mut(metal).unwrap().charge = 3;
    let donor = app.tab.doc.add_atom("N", Point::new(40., 0.));
    app.tab.doc.atom_mut(donor).unwrap().explicit_h = 2;
    let carbon = app.tab.doc.add_atom("C", Point::new(80., 0.));
    app.tab.doc.add_bond(donor, carbon, 1, "plain");
    app.tab.doc.atom_mut(donor).unwrap().label_h = 2;
    app.tab.doc.atom_mut(carbon).unwrap().label_h = 3;
    let original = app.tab.doc.clone();
    let history = app.tab.history.undo_frames().len();
    for status in [
        "Marked donor → metal contact added",
        "This marked donor is already coordinated to that metal",
    ] {
        let before = app.tab.doc.clone();
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(donor), &app.tab.doc);
        let _ = app.keyboard_drawing_action(Action::Mark);
        app.tab
            .keyboard_drawing
            .set_target(Target::Atom(metal), &app.tab.doc);
        let _ = app.keyboard_context_key("}");
        assert_eq!(app.status, status);
        assert!(!app.error);
        assert!(app.tab.keyboard_drawing.marked().is_none());
        assert_eq!(app.tab.doc.atoms, original.atoms);
        assert_eq!(app.tab.doc.bonds.len(), original.bonds.len() + 1);
        assert_eq!(app.tab.history.undo_frames().len(), history + 1);
        if before != original {
            assert_eq!(app.tab.doc, before);
        }
    }
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
}

/// Propylbenzene: [chain end, chain middle, ring CH].
fn propylbenzene(doc: &mut Document, x: f32) -> [u64; 3] {
    let ring: Vec<_> = (0..6)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::FRAC_PI_3;
            doc.add_atom("C", Point::new(x + 42. * angle.cos(), 42. * angle.sin()))
        })
        .collect();
    for i in 0..6 {
        doc.add_bond(ring[i], ring[(i + 1) % 6], 1 + (i as u8 % 2), "plain");
    }
    let a = doc.add_atom("C", Point::new(x + 84., 0.));
    let b = doc.add_atom("C", Point::new(x + 105., 36.));
    let c = doc.add_atom("C", Point::new(x + 147., 36.));
    doc.add_bond(ring[0], a, 1, "plain");
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    [c, b, ring[3]]
}

/// Growing a molecule that has a reaction role keeps the role on the whole
/// molecule, for a reaction made by the shortcut or by hand, before and after
/// a save and reopen.
#[test]
fn keys_edit_reaction_participants() {
    enum Step {
        Key(Target, &'static str),
        Connect(u64, u64),
        Click(u64),
    }
    let mut failures = Vec::new();
    let mut grown = 0;
    for variant in ["shortcut", "manual", "shortcut reopened", "manual reopened"] {
        let mut app = app();
        let reactant = propylbenzene(&mut app.tab.doc, 0.);
        let product = if variant.starts_with("shortcut") {
            app.tab.selected = vec![reactant[0]];
            let _ = app.update(Message::Shortcut(
                super::super::shortcuts::Action::ReactionCopy,
            ));
            assert!(!app.error, "{}", app.status);
            // The copy follows the original atoms in the same order.
            let ids: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
            reactant.map(|id| ids[ids.iter().position(|i| *i == id).unwrap() + ids.len() / 2])
        } else {
            let product = propylbenzene(&mut app.tab.doc, 400.);
            let arrow = app.tab.doc.next_id();
            app.tab.doc.arrows.push(reshiki::document::Arrow {
                arc: None,
                start_anchor: None,
                end_anchor: None,
                id: arrow,
                start: Point::new(200., 0.),
                end: Point::new(300., 0.),
                kind: "forward".into(),
                control: None,
                cubic: None,
                nodes: Vec::new(),
                style: None,
                purpose: Default::default(),
            });
            for (ids, role) in [
                (reactant, reshiki::reactions::Role::Reactant),
                (product, reshiki::reactions::Role::Product),
            ] {
                reshiki::reactions::assign(&mut app.tab.doc, arrow, &ids[..1], role).unwrap();
            }
            product
        };
        if variant.ends_with("reopened") {
            app.tab.doc = Document::from_json(&serde_json::to_vec(&app.tab.doc).unwrap()).unwrap();
        }
        app.tab.doc.validate().unwrap();
        let base = app.tab.doc.clone();
        // The same drawing without roles says what each edit must do.
        let mut plain = base.clone();
        plain.reactions.clear();
        let mut cases = Vec::new();
        for (side, atoms) in [("reactant", reactant), ("product", product)] {
            for (place, id) in ["chain end", "chain middle", "ring"].into_iter().zip(atoms) {
                for key in [
                    "1", "2", "4", "5", "8", "9", "0", ",", "z", "K", "k", "d", "+", "-", "3", "6",
                    "7", "v", "u", "a", "j", "J", "o", "n", "m", "O", "P", "e", "A", "E", "F", "N",
                    "y", "Z", "M", "H", "Q",
                ] {
                    cases.push((
                        format!("key {key} on {side} {place}"),
                        Step::Key(Target::Atom(id), key),
                    ));
                }
            }
            let bond = Target::Bond(atoms[0].min(atoms[1]), atoms[0].max(atoms[1]));
            for key in [
                "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "z", "v", "a", "w",
            ] {
                cases.push((format!("key {key} on {side} bond"), Step::Key(bond, key)));
            }
            cases.push((
                format!("connect on {side}"),
                Step::Connect(atoms[0], atoms[2]),
            ));
            cases.push((
                format!("bond tool click on {side} ring"),
                Step::Click(atoms[2]),
            ));
        }
        let blank = Target::Blank(Point::new(0., 300.));
        for key in ["1", "6", "n", "O", "j"] {
            cases.push((
                format!("key {key} on the empty hotspot"),
                Step::Key(blank, key),
            ));
        }
        let run = |app: &mut App, doc: &Document, step: &Step| {
            app.tab.doc = doc.clone();
            app.tab.selected.clear();
            app.tab.keyboard_drawing.clear_mark();
            app.error = false;
            app.status.clear();
            let target = |app: &mut App, target| {
                app.tab.keyboard_drawing.set_target(target, &app.tab.doc);
            };
            match *step {
                Step::Key(at, key) => {
                    target(app, at);
                    let _ = app.context_key(key);
                }
                Step::Connect(a, b) => {
                    target(app, Target::Atom(a));
                    let _ = app.context_key("[");
                    target(app, Target::Atom(b));
                    let _ = app.context_key("]");
                }
                // The bond tool's click on a ring atom shares this growth.
                Step::Click(id) => {
                    let end = reshiki::projection::growth::Plane::at(&app.tab.doc, id)
                        .and_then(|plane| plane.outward(42.))
                        .unwrap();
                    match reshiki::projection::growth::place(
                        &app.tab.doc,
                        id,
                        end,
                        "C",
                        reshiki::bonds::BondPreset::Single,
                    ) {
                        Ok((doc, _)) => app.tab.doc = doc,
                        Err(error) => {
                            app.error = true;
                            app.status = error;
                        }
                    }
                }
            }
            (app.error, app.status.clone(), app.tab.doc.clone())
        };
        for (what, step) in &cases {
            let want = run(&mut app, &plain, step);
            let (error, status, mut doc) = run(&mut app, &base, step);
            grown += usize::from(doc.atoms.len() > base.atoms.len());
            let assigned = doc.reactions[0]
                .ids()
                .iter()
                .filter(|id| doc.atom(**id).is_some())
                .count();
            let outside = if matches!(step, Step::Key(Target::Blank(_), _)) {
                doc.atoms.len() - base.atoms.len()
            } else {
                0
            };
            doc.reactions.clear();
            if assigned + outside != doc.atoms.len() {
                failures.push(format!("{variant}: {what} left atoms outside the reaction"));
            } else if (error, &status, &doc) != (want.0, &want.1, &want.2) {
                failures.push(format!(
                    "{variant}: {what}: {status:?}, without roles {:?}",
                    want.1
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    // Most of these edits add atoms; a run that refuses them all proves nothing.
    assert!(grown > 400, "{grown} edits added atoms");
}
