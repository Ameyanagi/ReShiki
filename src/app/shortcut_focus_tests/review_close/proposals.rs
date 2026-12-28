use super::*;
use crate::app::{cycles, reaction_mapping};
use reshiki::{
    document::{Arrow, Point},
    reactions::{self, Role},
};

fn reaction_app(selected_single_atom: bool) -> App {
    let mut app = drawing_app();
    let reactants = app.tab.selected.clone();
    assert_eq!(reactants, [1, 2, 3]);
    let atoms = app.tab.doc.atoms.clone();
    let bonds = app.tab.doc.bonds.clone();
    let mut products = Vec::new();
    for atom in &atoms {
        products.push(app.tab.doc.add_atom(
            &atom.element,
            Point::new(atom.position.x + 360., atom.position.y),
        ));
    }
    for bond in &bonds {
        let product = |id| products[atoms.iter().position(|atom| atom.id == id).unwrap()];
        app.tab
            .doc
            .add_bond(product(bond.a), product(bond.b), bond.order, &bond.display);
    }
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(140., 0.),
        Point::new(260., 0.),
        Default::default(),
        Default::default(),
    ));
    reactions::assign(&mut app.tab.doc, arrow, &reactants, Role::Reactant).unwrap();
    reactions::assign(&mut app.tab.doc, arrow, &products, Role::Product).unwrap();
    app.tab.selected = if selected_single_atom {
        vec![reactants[0]]
    } else {
        app.tab.doc.all_ids()
    };
    app.tab.saved = app.tab.doc.clone();
    app
}

fn catalytic_cycle_app() -> App {
    let mut app = drawing_app();
    let first = app.tab.selected.clone();
    let atoms = app.tab.doc.atoms.clone();
    let bonds = app.tab.doc.bonds.clone();
    let mut second = Vec::new();
    for atom in &atoms {
        second.push(app.tab.doc.add_atom(
            &atom.element,
            Point::new(atom.position.x + 360., atom.position.y),
        ));
    }
    for bond in &bonds {
        let mapped = |id| second[atoms.iter().position(|atom| atom.id == id).unwrap()];
        app.tab
            .doc
            .add_bond(mapped(bond.a), mapped(bond.b), bond.order, &bond.display);
    }
    let all: Vec<u64> = first.into_iter().chain(second).collect();
    let (cycle_id, _) = reshiki::cycles::make(&mut app.tab.doc, &all).unwrap();
    app.tab.doc.validate().unwrap();
    app.tab.selected = vec![cycle_id];
    app.tab.saved = app.tab.doc.clone();
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Properties;
    app
}

fn inspector_scroll_y(ui: &mut Ui, app: &App) -> f32 {
    struct ScrollY(Option<f32>);
    impl Operation for ScrollY {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn scrollable(
            &mut self,
            id: Option<&Id>,
            _: Rectangle,
            _: Rectangle,
            translation: iced::Vector,
            _: &mut dyn iced::advanced::widget::operation::Scrollable,
        ) {
            if id == Some(&Id::new("inspector-content")) {
                self.0 = Some(translation.y);
            }
        }
    }
    let mut scroll = ScrollY(None);
    ui.inspect(app, &mut scroll);
    scroll.0.expect("inspector-content scrollable")
}

/// Start Auto-map through the real Auto-map button and let the worker task
/// complete naturally, with no manual focus calls.
async fn run_real_auto_map(ui: &mut Ui, selected_single_atom: bool) -> App {
    let mut app = reaction_app(selected_single_atom);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    click_running_tasks(ui, &mut app, "mapping.auto").await;
    assert!(app.tab.mapping.proposal().is_some());
    assert!(!app.tab.mapping.is_pending());
    app
}

fn assert_apply_focused_and_visible(ui: &mut Ui, app: &App) {
    let snapshot = ui.semantics(app);
    let control = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "mapping.apply")
        .expect("mapping.apply present");
    assert!(control.enabled && control.focused, "{control:?}");
    assert!(control.visible_bounds.is_some(), "{control:?}");
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn review_close_returns_focus_mapping_apply() {
    let mut ui = Ui::new().await;
    // Also check with a single selected atom so an unfocused Return would
    // otherwise open the atom label editor instead of applying maps.
    for single_atom in [false, true] {
        let mut app = run_real_auto_map(&mut ui, single_atom).await;
        let selected = app.tab.selected.clone();
        let atoms = app.tab.doc.atoms.len();
        let bonds = app.tab.doc.bonds.len();
        assert_apply_focused_and_visible(&mut ui, &app);
        ui.key(
            &mut app,
            Key::Named(Named::Enter),
            Code::Enter,
            Modifiers::empty(),
            None,
        )
        .await;
        assert!(
            app.tab.atom_text.is_none(),
            "Return accepts Apply maps instead of editing an atom label"
        );
        assert!(app.tab.mapping.proposal().is_none(), "review closed");
        assert!(
            ui.semantics(&app)
                .nodes
                .iter()
                .all(|node| node.id != "mapping.apply" && node.id != "mapping.discard"),
            "the proposal controls leave the real widget tree"
        );
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.status, "Atom mapping updated");
        assert_eq!(app.tab.doc.atoms.len(), atoms);
        assert_eq!(app.tab.doc.bonds.len(), bonds);
        assert!(app.tab.doc.atoms.iter().all(|atom| atom.map_num != 0));
        assert_eq!(app.tab.selected, selected);
        assert_eq!(app.tab.history.undo_frames().len(), 1);
        assert_canvas_delete(&mut ui, &mut app).await;
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn catalytic_step_auto_map_focuses_apply_for_return_without_manual_focus() {
    let mut ui = Ui::new().await;
    let mut app = catalytic_cycle_app();
    let selected = app.tab.selected.clone();
    let task = app.update(Message::Cycle(cycles::Action::AutoMap));
    ui.run_task(&mut app, task).await;
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert!(app.tab.mapping.proposal().is_some());
    assert!(!app.tab.mapping.is_pending());
    assert_apply_focused_and_visible(&mut ui, &app);

    ui.key(
        &mut app,
        Key::Named(Named::Enter),
        Code::Enter,
        Modifiers::empty(),
        None,
    )
    .await;
    assert!(app.tab.atom_text.is_none());
    assert!(app.tab.mapping.proposal().is_none());
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.status, "Atom mapping updated");
    assert!(app.tab.doc.atoms.iter().all(|atom| atom.map_num != 0));
    assert_eq!(app.tab.selected, selected);
    assert_eq!(app.tab.history.undo_frames().len(), 1);
    assert_canvas_delete(&mut ui, &mut app).await;
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn review_close_returns_focus_mapping_discard() {
    let mut ui = Ui::new().await;
    let mut app = run_real_auto_map(&mut ui, false).await;
    let drawing = app.tab.doc.clone();
    let selected = app.tab.selected.clone();
    assert_apply_focused_and_visible(&mut ui, &app);
    // Tab moves from the auto-focused Apply maps to Discard.
    ui.key(
        &mut app,
        Key::Named(Named::Tab),
        Code::Tab,
        Modifiers::empty(),
        None,
    )
    .await;
    let snapshot = ui.semantics(&app);
    let discard = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "mapping.discard")
        .expect("mapping.discard present");
    assert!(discard.enabled && discard.focused, "{discard:?}");
    ui.key(
        &mut app,
        Key::Named(Named::Enter),
        Code::Enter,
        Modifiers::empty(),
        None,
    )
    .await;
    assert!(app.tab.mapping.proposal().is_none(), "review closed");
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.status, "Atom-map proposal discarded");
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.selected, selected);
    assert!(!app.tab.history.can_undo());
    assert_canvas_delete(&mut ui, &mut app).await;
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn auto_map_completion_does_not_steal_focus_or_scroll_when_user_moved_to_another_field() {
    let mut ui = Ui::new().await;
    let mut app = reaction_app(true);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    // Start the real Auto-map worker, then hold its task while the user moves
    // focus into the Atom map field.
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    let bounds = ui
        .semantics(&app)
        .nodes
        .into_iter()
        .find(|node| node.id == "mapping.atom")
        .and_then(|node| node.visible_bounds)
        .expect("mapping.atom visible");
    ui.click(&mut app, bounds.center());
    assert!(ui.input(&app, "mapping.atom").1);
    let scroll_before = inspector_scroll_y(&mut ui, &app);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    assert!(
        ui.input(&app, "mapping.atom").1,
        "completion must not steal focus from another field"
    );
    assert!(
        !ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "mapping.apply" && node.focused),
        "mapping.apply must not steal focus"
    );
    assert!(
        (inspector_scroll_y(&mut ui, &app) - scroll_before).abs() < 0.5,
        "completion must not scroll while another field owns focus"
    );
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn auto_map_completion_does_not_steal_tab_focus_or_scroll_after_leaving_workflow() {
    let mut ui = Ui::new().await;

    // Case 1: user switched to Import and focused its input while mapping ran.
    let mut app = reaction_app(false);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    open_import(&mut ui, &mut app).await;
    let import_id = app.import_input_id();
    assert!(ui.input(&app, import_id).1);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    assert_eq!(app.inspector_tab, InspectorTab::Import);
    assert!(
        ui.input(&app, import_id).1,
        "completion must not steal focus or change inspector tab"
    );

    // Case 2: user stayed on Reactions but switched to Bond tool to draw.
    let mut app = reaction_app(false);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    let _ = app.update(Message::Tool(Tool::Bond(1)));
    let scroll_before = inspector_scroll_y(&mut ui, &app);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    assert_eq!(app.tool, Tool::Bond(1));
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    ui.assert_unfocused(&app);
    assert!(
        (inspector_scroll_y(&mut ui, &app) - scroll_before).abs() < 0.5,
        "leaving the workflow must not scroll or steal focus"
    );
}

#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn auto_map_completion_disarms_focus_after_canvas_navigation_mode_toggle_or_held_pointer() {
    let mut ui = Ui::new().await;

    // Case 1: keyboard drawing hotspot navigation in Select while mapping runs.
    let mut app = reaction_app(false);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    let initial_target = app.tab.keyboard_drawing.target();
    ui.key(
        &mut app,
        Key::Named(Named::ArrowRight),
        Code::ArrowRight,
        Modifiers::SHIFT,
        None,
    )
    .await;
    assert_ne!(app.tab.keyboard_drawing.target(), initial_target);
    let scroll_before = inspector_scroll_y(&mut ui, &app);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    ui.assert_unfocused(&app);
    assert!(
        (inspector_scroll_y(&mut ui, &app) - scroll_before).abs() < 0.5,
        "canvas hotspot navigation must disarm auto-scroll and auto-focus"
    );
    // Return now acts on the navigated canvas target instead of applying maps.
    ui.key(
        &mut app,
        Key::Named(Named::Enter),
        Code::Enter,
        Modifiers::empty(),
        None,
    )
    .await;
    assert!(app.tab.atom_text.is_some());
    assert!(app.tab.mapping.proposal().is_some());
    assert!(app.tab.doc.atoms.iter().all(|atom| atom.map_num == 0));

    // Case 2: F8 toggles keyboard drawing off in Select while mapping runs.
    let mut app = reaction_app(false);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    ui.key(
        &mut app,
        Key::Named(Named::F8),
        Code::F8,
        Modifiers::empty(),
        None,
    )
    .await;
    assert!(!app.tab.keyboard_drawing.enabled());
    let scroll_before = inspector_scroll_y(&mut ui, &app);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    ui.assert_unfocused(&app);
    assert!(
        (inspector_scroll_y(&mut ui, &app) - scroll_before).abs() < 0.5,
        "F8 mode toggle must disarm auto-scroll and auto-focus"
    );

    // Case 3: a pointer drag is still held on the canvas with no selection change.
    let mut app = reaction_app(false);
    let task = app.update(Message::Mapping(reaction_mapping::Action::Open));
    ui.run_task(&mut app, task).await;
    let worker = app.update(Message::Mapping(reaction_mapping::Action::Auto));
    assert!(app.tab.mapping.is_pending());
    app.canvas_pointer.press();
    assert!(app.canvas_pointer.held());
    let scroll_before = inspector_scroll_y(&mut ui, &app);

    ui.run_task(&mut app, worker).await;
    assert!(app.tab.mapping.proposal().is_some());
    ui.assert_unfocused(&app);
    assert!(
        (inspector_scroll_y(&mut ui, &app) - scroll_before).abs() < 0.5,
        "a held canvas pointer drag must disarm auto-scroll and auto-focus"
    );
}
