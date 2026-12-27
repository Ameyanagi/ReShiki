use super::*;
use reshiki::document::{Arrow, Document, Point};

#[test]
fn arrow_semantics_refusal_does_not_edit_the_drawing() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("C", Point::default());
    app.tab.doc.arrows.push(Arrow::new(
        app.tab.doc.next_id(),
        Point::new(80., 0.),
        Point::new(160., 0.),
        Preset::Resonance,
        ArrowStyle::preset(Preset::Resonance),
    ));
    app.tab.selected = vec![atom];
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Reaction(Action::Assign(Role::Reactant)));
    assert!(app.error);
    assert!(app.status.contains("Resonance"), "{}", app.status);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

fn unassigned_step() -> (App, [u64; 4]) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 2, "plain");
    let c = app.tab.doc.add_atom("C", Point::new(286., 0.));
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(226., 0.),
        Default::default(),
        Default::default(),
    ));
    app.tab.saved = app.tab.doc.clone();
    (app, [arrow, a, b, c])
}

#[test]
fn select_reaction_uses_the_preview_without_assigning_or_editing() {
    let (mut app, [arrow, a, b, c]) = unassigned_step();
    let revision = app.tab.revision;
    app.set_selection(vec![arrow]);
    let _ = app.update(Message::Reaction(Action::Preview));
    let shown = app.reaction_preview().unwrap().ids();
    assert_eq!(shown, [arrow, a, b, c]);
    let _ = app.update(Message::Reaction(Action::SelectAll));
    assert_eq!(app.tab.selected, shown);
    assert_eq!(app.reaction_preview().unwrap().ids(), shown);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.dirty());
    assert!(app.tab.doc.reactions.is_empty());

    // Selecting directly from the panel should find the same participants.
    let _ = app.update(Message::Reaction(Action::Preview));
    assert!(app.reaction_preview().is_none());
    app.set_selection(vec![arrow]);
    let _ = app.update(Message::Reaction(Action::SelectAll));
    assert_eq!(app.tab.selected, shown);
    assert_eq!(app.tab.revision, revision);
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());
}

#[test]
fn selecting_an_unresolved_reaction_preserves_the_current_selection() {
    let (mut app, [arrow, _, _, product]) = unassigned_step();
    app.tab.doc.atom_mut(product).unwrap().position = Point::new(163., 0.);
    app.tab.saved = app.tab.doc.clone();
    app.set_selection(vec![arrow]);
    let _ = app.update(Message::Reaction(Action::SelectAll));
    assert!(app.error);
    assert_eq!(app.tab.selected, [arrow]);
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn compact_reaction_controls_show_discovered_roles_and_keep_exports_manual() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, [arrow, a, b, c]) = unassigned_step();
    let size = iced::Size::new(990., 708.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    let _ = app.update(Message::Reaction(Action::Choose(arrow)));
    let node = |ui: &mut Ui, app: &App, id: &str| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("Missing {id}"))
    };
    let preview = node(&mut ui, &app, "reaction.preview");
    let select = node(&mut ui, &app, "reaction.select");
    for action in [&preview, &select] {
        assert!(action.enabled && action.visible_bounds.is_some());
        assert!(
            action.bounds.height < 40.,
            "{} {:?}",
            action.name,
            action.bounds
        );
    }
    assert!(preview.bounds.x + preview.bounds.width <= select.bounds.x);
    ui.activate(&mut app, "reaction.preview");
    assert_eq!(node(&mut ui, &app, "reaction.preview").name, "Hide preview");
    for role in ["Reactant", "Product"] {
        assert!(
            node(&mut ui, &app, &format!("reaction.assign-{role}"))
                .name
                .contains("1 detected")
        );
    }
    assert!(!node(&mut ui, &app, "reaction.export-rxn").enabled);
    ui.activate(&mut app, "reaction.select");
    assert_eq!(app.tab.selected, [arrow, a, b, c]);
    assert!(!app.dirty());
    app.set_selection(vec![a]);
    ui.activate(&mut app, "reaction.assign-Reactant");
    assert!(app.reaction_preview().is_none());
    assert!(
        node(&mut ui, &app, "reaction.assign-Reactant")
            .name
            .contains("1 assigned")
    );
    assert!(node(&mut ui, &app, "reaction.clear-selected").enabled);
    app.set_selection(vec![c]);
    assert!(!node(&mut ui, &app, "reaction.clear-selected").enabled);
    ui.activate(&mut app, "reaction.assign-Product");
    assert!(node(&mut ui, &app, "reaction.export-rxn").enabled);
    ui.activate(&mut app, "reaction.part-Reactant-0");
    assert_eq!(app.tab.selected, [a, b]);
}

#[test]
fn role_edits_are_undoable_and_arrow_reversal_swaps_roles() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let c = app.tab.doc.add_atom("C", Point::new(300., 0.));
    app.tab.doc.arrows.push(Arrow::new(
        4,
        Point::new(100., 0.),
        Point::new(240., 0.),
        Default::default(),
        Default::default(),
    ));
    app.tab.saved = app.tab.doc.clone();
    let original = app.tab.doc.clone();
    app.tab.selected = vec![a];
    let _ = app.update(Message::Reaction(Action::Assign(Role::Reactant)));
    assert_eq!(app.tab.doc.reactions[0].reactants[0].atoms, [a, b]);
    assert!(app.dirty());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Redo);
    app.tab.selected = vec![c];
    let _ = app.update(Message::Reaction(Action::Assign(Role::Product)));
    let ready = app.tab.doc.clone();
    app.tab.selected = vec![4];
    app.sync_arrows();
    assert_eq!(app.inspector_tab, InspectorTab::Reactions);
    let _ = app.update(Message::ArrowAction(super::super::arrows::Action::Reverse));
    assert_eq!(
        app.tab.doc.reactions[0].reactants,
        ready.reactions[0].products
    );
    assert_eq!(
        app.tab.doc.reactions[0].products,
        ready.reactions[0].reactants
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, ready);
    // An incompatible chemistry edit is rejected as a whole.
    app.tab.doc.add_bond(a, c, 1, "plain");
    app.changed(ready.clone());
    assert!(app.error);
    assert_eq!(app.tab.doc, ready);
    let _ = app.update(Message::Reaction(Action::SelectAll));
    assert_eq!(app.tab.selected.len(), 4);
    let _ = app.update(Message::Reaction(Action::Unlink));
    assert!(app.tab.doc.reactions.is_empty());
    assert_eq!(app.tab.doc.atoms, ready.atoms);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, ready);
}

#[test]
fn an_arrow_is_named_by_its_panel_column_title() {
    use reshiki::graphics::{
        BracketSides, Graphic, GraphicKind,
        panel::{Divider, Panel},
    };
    let mut doc = Document::default();
    let mut g = Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        Point::new(0., 0.),
        Point::new(400., 100.),
        Default::default(),
        BracketSides::Both,
        false,
    );
    g.panel = Some(Panel {
        titles: vec!["Previous work".into(), "This work".into()],
        dividers: vec![Divider {
            vertical: true,
            at: 0.5,
        }],
        ..Default::default()
    });
    doc.graphics.push(g);
    let arrow = |id, x: f32| {
        Arrow::new(
            id,
            Point::new(x, 50.),
            Point::new(x + 60., 50.),
            Default::default(),
            Default::default(),
        )
    };
    assert_eq!(panel_title(&doc, &arrow(2, 50.)), Some("Previous work"));
    assert_eq!(panel_title(&doc, &arrow(3, 250.)), Some("This work"));
    // Outside every panel, the arrow keeps its kind for a name.
    assert_eq!(panel_title(&doc, &arrow(4, 500.)), None);
    // Turned a quarter turn, the columns sit one above the other.
    let g = &mut doc.graphics[0];
    (g.origin, g.axis_x, g.axis_y) = (
        Point::new(100., 0.),
        Point::new(0., 400.),
        Point::new(-100., 0.),
    );
    let down = |id, y: f32| {
        Arrow::new(
            id,
            Point::new(50., y),
            Point::new(50., y + 60.),
            Default::default(),
            Default::default(),
        )
    };
    assert_eq!(panel_title(&doc, &down(5, 50.)), Some("Previous work"));
    assert_eq!(panel_title(&doc, &down(6, 250.)), Some("This work"));
}
