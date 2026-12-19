use super::*;
use crate::canvas::Edit;

fn drawing() -> (App, [u64; 3]) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    let ids = [
        app.tab.doc.add_atom("C", Point::new(0., 0.)),
        app.tab.doc.add_atom("C", Point::new(42., 0.)),
        app.tab.doc.add_atom("C", Point::new(84., 0.)),
    ];
    app.tab.doc.add_bond(ids[0], ids[1], 1, "plain");
    app.tab.doc.add_bond(ids[1], ids[2], 1, "plain");
    (app, ids)
}

fn delete_key(app: &mut App, named: Named) {
    let key = Key::Named(named);
    let _ = app.update(key_message(&key, &key, Modifiers::empty()).unwrap());
}

fn one_undo(app: &mut App, before: &Document) {
    let after = app.tab.doc.clone();
    assert_ne!(&after, before);
    let _ = app.update(Message::Undo);
    assert_eq!(&app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn delete_keys_remove_hovered_atoms_without_a_selection() {
    for enabled in [false, true] {
        for named in [Named::Delete, Named::Backspace] {
            let (mut app, ids) = drawing();
            if !enabled {
                app.tab.keyboard_drawing.leave();
            }
            let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(42., 0.)))));
            let before = app.tab.doc.clone();
            assert!(app.tab.selected.is_empty());

            delete_key(&mut app, named);

            assert!(app.tab.doc.atom(ids[1]).is_none());
            assert_eq!(app.tab.doc.atoms.len(), 2);
            assert!(app.tab.doc.bonds.is_empty());
            assert!(!app.error, "{}", app.status);
            one_undo(&mut app, &before);
        }
    }
}

#[test]
fn delete_keys_remove_only_the_hovered_bond_without_a_selection() {
    for enabled in [false, true] {
        for named in [Named::Delete, Named::Backspace] {
            let (mut app, ids) = drawing();
            if !enabled {
                app.tab.keyboard_drawing.leave();
            }
            let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(21., 0.)))));
            let before = app.tab.doc.clone();
            assert!(app.tab.selected.is_empty());

            delete_key(&mut app, named);

            assert_eq!(app.tab.doc.atoms.len(), before.atoms.len());
            for atom in &before.atoms {
                assert_eq!(app.tab.doc.atom(atom.id).unwrap().position, atom.position);
            }
            assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
            assert_eq!(app.tab.doc.bonds.len(), 1);
            assert!(app.tab.doc.bond_between(ids[1], ids[2]).is_some());
            assert!(!app.error, "{}", app.status);
            one_undo(&mut app, &before);
        }
    }
}

fn model_over_source(point: Point) -> (App, [u64; 2]) {
    use reshiki::models3d::{self, Display};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, ids, _) = crate::canvas::tilt::shown(Display::Both);
    app.tab.doc = doc;
    let origin = models3d::frame_origin(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    let _ = app.update(Message::Canvas(Edit::MoveModelView(
        ids[0],
        Point::new(point.x - origin.x, point.y - origin.y),
    )));
    let _ = app.update(Message::Canvas(Edit::Select(vec![])));
    let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
    assert!(app.tab.selected.is_empty());
    assert_eq!(
        crate::canvas::selected_model_at(&app.tab.doc, point, 10.),
        Some(ids[0])
    );
    (app, ids)
}

#[test]
fn hover_delete_cannot_reach_source_atoms_or_bonds_behind_a_both_view() {
    use reshiki::keyboard_drawing::Target;

    for point in [
        Point::new(-20., 0.),
        Point::new(0., 7.5),
        Point::new(20., 15.),
    ] {
        for named in [Named::Delete, Named::Backspace] {
            for keyboard in [false, true] {
                let (mut app, _) = model_over_source(point);
                if !keyboard {
                    app.tab.keyboard_drawing.leave();
                }
                let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
                assert_ne!(
                    app.hovered_target(),
                    (None, None),
                    "Source chemistry lies underneath"
                );
                if keyboard {
                    assert!(app.keyboard_drawing_active());
                    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(point));
                }
                let before = app.tab.doc.clone();
                let revision = app.tab.revision;
                let undo = app.tab.history.undo_frames().count();

                delete_key(&mut app, named);

                assert_eq!(app.tab.doc, before);
                assert_eq!(app.tab.revision, revision);
                assert_eq!(app.tab.history.undo_frames().count(), undo);
                assert!(!app.error, "{}", app.status);
            }
        }
    }
}

#[test]
fn explicit_keyboard_delete_targets_keep_precedence_over_a_covering_both_view() {
    use reshiki::keyboard_drawing::Target;

    for bond in [false, true] {
        for named in [Named::Delete, Named::Backspace] {
            let point = if bond {
                Point::new(0., 7.5)
            } else {
                Point::new(-20., 0.)
            };
            let (mut app, ids) = model_over_source(point);
            app.tab.keyboard_drawing.enter(
                &app.tab.doc,
                &[],
                app.tab.camera.center,
                app.tab.file_epoch,
            );
            app.tab.keyboard_drawing.set_target(
                if bond {
                    Target::Bond(ids[0], ids[1])
                } else {
                    Target::Atom(ids[0])
                },
                &app.tab.doc,
            );

            delete_key(&mut app, named);

            assert_eq!(app.tab.doc.atom(ids[0]).is_some(), bond);
            assert!(app.tab.doc.atom(ids[1]).is_some());
            assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
            assert!(!app.error, "{}", app.status);
        }
    }
}

#[test]
fn uncovered_hover_delete_still_removes_source_bonds_beside_a_both_view() {
    for named in [Named::Delete, Named::Backspace] {
        let point = Point::new(0., 7.5);
        let (mut app, ids) = model_over_source(point);
        let _ = app.update(Message::Canvas(Edit::MoveModelView(
            ids[0],
            Point::new(400., 0.),
        )));
        let _ = app.update(Message::Canvas(Edit::Select(vec![])));
        let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
        assert_eq!(
            crate::canvas::selected_model_at(&app.tab.doc, point, 10.),
            None
        );

        delete_key(&mut app, named);

        assert!(app.tab.doc.atom(ids[0]).is_some());
        assert!(app.tab.doc.atom(ids[1]).is_some());
        assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
        assert!(!app.error, "{}", app.status);
    }
}

#[test]
fn empty_keyboard_hotspot_does_not_block_current_pointer_deletion() {
    use reshiki::keyboard_drawing::Target;

    let (mut app, ids) = drawing();
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(21., 0.)))));
    app.tab
        .keyboard_drawing
        .set_target(Target::Blank(Point::new(200., 200.)), &app.tab.doc);

    delete_key(&mut app, Named::Delete);

    assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
    assert_eq!(app.tab.doc.atoms.len(), 3);
}

#[test]
fn stale_or_cleared_pointer_hover_does_not_delete_the_drawing() {
    for stale in [false, true] {
        let (mut app, _) = drawing();
        app.tab.keyboard_drawing.leave();
        let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(21., 0.)))));
        if stale {
            app.tab.file_epoch += 1;
        } else {
            let _ = app.update(Message::Canvas(Edit::Hover(None)));
        }
        let before = app.tab.doc.clone();
        let revision = app.tab.revision;

        delete_key(&mut app, Named::Delete);

        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn hidden_automatic_keyboard_target_does_not_delete_without_pointer_interaction() {
    let (mut app, _) = drawing();
    app.sync_keyboard_drawing();
    assert!(app.tab.keyboard_drawing.active());
    assert!(!app.tab.keyboard_drawing.shown());
    assert!(app.tab.hover.is_none());
    let before = app.tab.doc.clone();

    delete_key(&mut app, Named::Delete);

    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn delete_keys_ignore_a_hidden_nitrogen_target_after_switching_tabs() {
    use reshiki::keyboard_drawing::Target;

    for named in [Named::Delete, Named::Backspace] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let mut doc = Document::default();
        let nitrogen = doc.add_atom("N", Point::default());
        app.show_opened(doc, None);
        app.sync_keyboard_drawing();
        let original = app.tab.id;
        let _ = app.update(Message::New);
        assert_ne!(app.tab.id, original);
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Select(original)));
        assert_eq!(app.tab.id, original);
        assert_eq!(app.tool, Tool::Select);
        assert!(app.tab.selected.is_empty() && app.tab.hover.is_none());
        assert!(app.keyboard_drawing_active());
        assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(nitrogen));
        assert!(!app.tab.keyboard_drawing.shown());
        let before = app.tab.doc.clone();
        let revision = app.tab.revision;

        delete_key(&mut app, named);

        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
        assert!(app.tab.selected.is_empty());
        assert!(!app.tab.history.can_undo());

        // Select All leaves the automatic target hidden. Delete must remove
        // the selection, including the nitrogen, in one operation.
        let _ = app.update(Message::SelectAll);
        delete_key(&mut app, named);
        assert!(app.tab.doc.atoms.is_empty());
        one_undo(&mut app, &before);
    }
}

#[test]
fn delete_keys_reset_a_visible_keyboard_or_hovered_nitrogen_before_removing_it() {
    use reshiki::keyboard_drawing::Target;

    for named in [Named::Delete, Named::Backspace] {
        for keyboard in [false, true] {
            let (mut app, [_, nitrogen, _]) = drawing();
            let atom = app.tab.doc.atom_mut(nitrogen).unwrap();
            atom.element = "N".into();
            let position = atom.position;
            if keyboard {
                let right = Key::Named(Named::ArrowRight);
                let _ = app.update(key_message(&right, &right, Modifiers::SHIFT).unwrap());
                assert!(app.tab.hover.is_none());
            } else {
                let _ = app.update(Message::Canvas(Edit::Hover(Some(position))));
            }
            assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(nitrogen));
            assert!(app.tab.keyboard_drawing.shown());
            assert!(app.tab.selected.is_empty());

            delete_key(&mut app, named);
            assert_eq!(app.tab.doc.atom(nitrogen).unwrap().element, "C");
            delete_key(&mut app, named);
            assert!(app.tab.doc.atom(nitrogen).is_none());
        }
    }
}

#[test]
fn picked_bond_delete_commands_preserve_its_atoms_and_neighboring_bonds() {
    for command in [None, Some(Named::Delete), Some(Named::Backspace)] {
        let (mut app, ids) = drawing();
        let _ = app.update(Message::Canvas(Edit::SelectBond(
            ids[0],
            ids[1],
            Point::new(21., 0.),
        )));
        assert_eq!(app.selected_bond(), Some((ids[0], ids[1])));
        // Moving from the bond to Properties must retain its identity.
        let _ = app.update(Message::Canvas(Edit::Hover(None)));
        let before = app.tab.doc.clone();

        if let Some(named) = command {
            delete_key(&mut app, named);
        } else {
            let _ = app.update(Message::Delete);
        }

        assert_eq!(app.tab.doc.atoms.len(), 3);
        assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
        assert!(app.tab.doc.bond_between(ids[1], ids[2]).is_some());
        assert_eq!(app.tab.doc.bonds.len(), 1);
        assert!(app.tab.selected.is_empty());
        assert_eq!(app.selected_bond(), None);
        one_undo(&mut app, &before);
    }
}

#[test]
fn explicit_two_atom_selection_is_not_a_picked_bond() {
    for command in [None, Some(Named::Delete)] {
        let (mut app, ids) = drawing();
        let point = Point::new(21., 0.);
        let _ = app.update(Message::Canvas(Edit::SelectBond(ids[0], ids[1], point)));
        // A region, Shift-click, or double-click publishes an ordinary selection.
        let _ = app.update(Message::Canvas(Edit::SelectAt(vec![ids[0], ids[1]], point)));
        assert_eq!(app.selected_bond(), None);

        if let Some(named) = command {
            delete_key(&mut app, named);
        } else {
            let _ = app.update(Message::Delete);
        }

        assert!(app.tab.doc.atom(ids[0]).is_none());
        assert!(app.tab.doc.atom(ids[1]).is_none());
        assert!(app.tab.doc.atom(ids[2]).is_some());
    }
}

#[test]
fn shift_double_click_on_a_bond_leaves_an_ordinary_delete_selection() {
    use crate::canvas::{Camera, MoleculeCanvas, PreviewStyles, State};
    use iced::widget::canvas::Program;
    use iced::{Event, Rectangle, Size, mouse};

    let (mut app, [a, b, c]) = drawing();
    app.tab.doc.delete(&[c]);
    let at = Point::new(21., 0.);
    let _ = app.update(Message::Canvas(Edit::SelectBond(a, b, at)));
    assert_eq!(app.selected_bond(), Some((a, b)));
    let bounds = Rectangle::with_size(Size::new(400., 300.));
    let camera = Camera {
        center: at,
        zoom: 1.,
    };
    let cursor = mouse::Cursor::Available(bounds.center());
    let mut shift_click = |state: &mut State, expected: &[u64]| {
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
        canvas.keyboard_target = Some(at);
        for event in [
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(Modifiers::SHIFT)),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ] {
            canvas.update(state, &event, bounds, cursor);
        }
        let edit = canvas
            .update(
                state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap();
        assert!(matches!(&edit, Edit::SelectAt(ids, point) if ids == expected && *point == at));
        let _ = app.update(Message::Canvas(edit));
        assert_eq!(app.tab.selected, expected);
        assert!(app.tab.selected_bond.is_none());
    };
    // Both endpoints were already selected. The second click must keep
    // the molecule deselected, even with a keyboard target on the bond.
    let mut remove = State::default();
    shift_click(&mut remove, &[]);
    shift_click(&mut remove, &[]);

    // A fresh pair selects the molecule as atoms, so Delete removes both.
    let mut select = State::default();
    shift_click(&mut select, &[a, b]);
    shift_click(&mut select, &[a, b]);
    delete_key(&mut app, Named::Delete);
    assert!(app.tab.doc.atoms.is_empty());
}

#[test]
fn selected_bond_wins_over_an_unrelated_hovered_heteroatom() {
    let (mut app, ids) = drawing();
    app.tab.doc.atom_mut(ids[2]).unwrap().element = "N".into();
    let _ = app.update(Message::Canvas(Edit::SelectBond(
        ids[0],
        ids[1],
        Point::new(21., 0.),
    )));
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(84., 0.)))));

    delete_key(&mut app, Named::Delete);

    assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
    assert_eq!(app.tab.doc.atom(ids[2]).unwrap().element, "N");
}

#[test]
fn context_menu_delete_picks_a_bond_without_selecting_its_atoms_for_deletion() {
    for already_selected in [false, true] {
        let (mut app, ids) = drawing();
        let point = Point::new(21., 0.);
        if already_selected {
            let _ = app.update(Message::Canvas(Edit::SelectBond(ids[0], ids[1], point)));
        }
        let _ = app.update(Message::Canvas(Edit::ContextMenu {
            position: iced::Point::ORIGIN,
            at: point,
            selected: vec![ids[0], ids[1]],
            hit: vec![ids[0], ids[1]],
        }));
        assert_eq!(app.selected_bond(), Some((ids[0], ids[1])));

        let _ = app.update(Message::Delete);

        assert_eq!(app.tab.doc.atoms.len(), 3);
        assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
        assert!(app.tab.doc.bond_between(ids[1], ids[2]).is_some());
    }
}

#[test]
fn context_menu_in_blank_selection_space_does_not_invent_bond_identity() {
    let (mut app, ids) = drawing();
    app.set_selection(vec![ids[0], ids[1]]);
    let _ = app.update(Message::Canvas(Edit::ContextMenu {
        position: iced::Point::ORIGIN,
        at: Point::new(21., 15.),
        selected: vec![ids[0], ids[1]],
        hit: vec![],
    }));
    assert_eq!(app.selected_bond(), None);

    let _ = app.update(Message::Delete);

    assert!(app.tab.doc.atom(ids[0]).is_none());
    assert!(app.tab.doc.atom(ids[1]).is_none());
}

#[test]
fn bond_deletion_reconciles_ring_fills_and_is_one_undo_step() {
    let (mut app, _) = drawing();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let ids = app.tab.doc.all_ids();
    let painted = reshiki::ring_fills::apply(
        &mut app.tab.doc,
        &ids,
        Some(reshiki::palette::Color::Custom([18, 52, 86])),
    );
    assert_eq!(painted, 1);
    let bond = app.tab.doc.bonds[0].clone();
    let a = app.tab.doc.atom(bond.a).unwrap().position;
    let b = app.tab.doc.atom(bond.b).unwrap().position;
    let _ = app.update(Message::Canvas(Edit::SelectBond(
        bond.a,
        bond.b,
        Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.),
    )));
    let before = app.tab.doc.clone();

    let _ = app.update(Message::Delete);

    assert_eq!(app.tab.doc.atoms.len(), before.atoms.len());
    assert_eq!(app.tab.doc.bonds.len(), before.bonds.len() - 1);
    assert!(app.tab.doc.ring_fills.is_empty());
    assert!(!app.error, "{}", app.status);
    one_undo(&mut app, &before);
}

#[test]
fn bond_deletion_prunes_link_definitions_like_the_eraser() {
    let (mut app, ids) = drawing();
    app.tab.doc.generic.links.push(reshiki::generic::LinkNode {
        atom: ids[1],
        min: 1,
        max: 3,
    });
    assert!(reshiki::generic::validate(&app.tab.doc).is_ok());
    let _ = app.update(Message::Canvas(Edit::SelectBond(
        ids[0],
        ids[1],
        Point::new(21., 0.),
    )));
    let before = app.tab.doc.clone();

    let _ = app.update(Message::Delete);

    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert!(app.tab.doc.bond_between(ids[0], ids[1]).is_none());
    assert!(app.tab.doc.generic.links.is_empty());
    assert!(!app.error, "{}", app.status);
    one_undo(&mut app, &before);
}
