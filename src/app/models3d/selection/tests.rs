use super::*;
use crate::app::{Message, context_menu, document_tab::DocumentTab, numeric_transforms, shortcuts};

fn selected_view() -> (App, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, atoms, _) = crate::canvas::tilt::shown(Display::Both);
    app.tab.doc = doc;
    app.tab.saved = app.tab.doc.clone();
    let atoms = atoms.to_vec();
    let _ = app.update(Message::Canvas(Edit::SelectModelView(atoms[0])));
    (app, atoms)
}

#[test]
fn a_frame_pick_keeps_model_and_calculation_scope_without_a_chemistry_hotspot() {
    let (mut app, atoms) = selected_view();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let undo = app.tab.history.undo_frames().count();
    assert_eq!(app.selected_model_view(), Some(atoms[0]));
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.selected_model(), Some((atoms.clone(), Some(0))));
    assert_eq!(app.xtb_target(), Some(atoms.clone()));
    assert_eq!(app.selection_summary(), "3D view");
    assert!(!app.keyboard_drawing_active());
    assert!(!app.tab.keyboard_drawing.active());

    for key in ["c", "1", "Enter"] {
        let _ = app.update(Message::ContextKey(key.into()));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
    }
    assert_eq!(app.tab.history.undo_frames().count(), undo);
    let _ = app.update(Message::Canvas(Edit::Select(vec![atoms[1]])));
    assert_eq!(app.selected_model_view(), None);
    assert_eq!(app.tab.selected, vec![atoms[1]]);
}

#[test]
fn nudge_and_resize_change_only_the_view_and_each_undo_restores_it() {
    let (mut app, atoms) = selected_view();
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::Shortcut(shortcuts::Action::Nudge(10., -1.)));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.revision, revision + 1);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.doc.science, before.science);
    assert_eq!(
        app.tab.doc.models[0].offset,
        before.models[0].offset.offset(10., -1.)
    );
    let moved = app.tab.doc.clone();
    let pivot = models3d::frame_origin(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    let _ = app.update(Message::Canvas(Edit::ResizeModels {
        ids: vec![atoms[0]],
        pivot,
        scale: 1.5,
    }));
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.doc.science, before.science);
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.selected_model_view(), Some(atoms[0]));
    assert_eq!(app.tab.doc.models[0].size, moved.models[0].size * 1.5);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, moved);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn deleting_a_view_hides_it_and_never_removes_source_atoms_or_the_model() {
    for keyboard in [false, true] {
        let (mut app, _) = selected_view();
        let before = app.tab.doc.clone();
        let undo = app.tab.history.undo_frames().count();
        let _ = app.update(if keyboard {
            Message::Shortcut(shortcuts::Action::DeleteKey)
        } else {
            Message::Delete
        });
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.atoms, before.atoms);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(app.tab.doc.science, before.science);
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
        assert_eq!(app.tab.doc.models[0].atoms, before.models[0].atoms);
        assert_eq!(app.tab.doc.models[0].generated, before.models[0].generated);
        assert!(app.tab.selected.is_empty());
        assert_eq!(app.selected_model_view(), None);
        assert_eq!(app.tab.history.undo_frames().count(), undo + 1);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
}

#[test]
fn frame_selection_is_tab_local_and_cannot_cross_a_file_epoch() {
    let (mut app, atoms) = selected_view();
    let first = std::mem::replace(&mut app.tab, DocumentTab::new(None, Default::default()));
    assert_eq!(app.selected_model_view(), None);
    let _second = std::mem::replace(&mut app.tab, first);
    assert_eq!(app.selected_model_view(), Some(atoms[0]));
    app.tab.file_epoch += 1;
    assert_eq!(app.selected_model_view(), None);
    let _ = app.update(Message::Tick);
    assert!(app.tab.selected_model_view.is_none());
}

#[test]
fn transform_commands_turn_the_model_and_other_geometry_commands_leave_sources_alone() {
    let (mut app, atoms) = selected_view();
    let before = app.tab.doc.clone();
    for transform in [
        Transform::Rotate(90.),
        Transform::TiltX(15.),
        Transform::TiltY(-30.),
    ] {
        let previous = app.tab.doc.models[0].rotation;
        let _ = app.update(Message::Transform(transform));
        assert_ne!(app.tab.doc.models[0].rotation, previous);
        assert_eq!(app.tab.doc.atoms, before.atoms);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(app.selected_model_view(), Some(atoms[0]));
    }
    let turned = app.tab.doc.clone();
    let undo = app.tab.history.undo_frames().count();
    for message in [
        Message::Duplicate,
        Message::Copy(true),
        Message::Group,
        Message::Ungroup,
        Message::Shortcut(shortcuts::Action::Join),
        Message::Shortcut(shortcuts::Action::MergeAtoms),
        Message::Cleanup(crate::app::cleanup::Action::Begin),
        Message::BondDepth(true),
        Message::Transform(Transform::FlipHorizontal),
        Message::Transform(Transform::FlipVertical),
        Message::Arrange(reshiki::editing::Arrange::AlignLeft),
        Message::NumericTransform(numeric_transforms::Action::Input(
            numeric_transforms::Field::Scale,
            "150".into(),
        )),
        Message::NumericTransform(numeric_transforms::Action::ApplyAll),
    ] {
        let _ = app.update(message);
        assert_eq!(app.tab.doc, turned);
        assert_eq!(app.tab.history.undo_frames().count(), undo);
    }
    let _ = app.update(Message::Escape);
    assert_eq!(app.selected_model_view(), None);
    assert!(app.tab.selected.is_empty());
}

#[test]
fn a_model_context_menu_keeps_its_view_target_and_delete_preserves_source_chemistry() {
    for already_selected in [false, true] {
        let (mut app, atoms) = selected_view();
        if !already_selected {
            app.set_selection(Vec::new());
        }
        let before = app.tab.doc.clone();
        let at = models3d::frame_origin(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
        let _ = app.update(Message::Canvas(Edit::ContextMenu {
            position: iced::Point::new(100., 100.),
            at,
            selected: atoms.clone(),
            hit: atoms.clone(),
        }));
        assert_eq!(app.selected_model_view(), Some(atoms[0]));
        assert!(app.selected_bond().is_none());
        assert!(app.context_menu.is_some());
        let _ = app.update(Message::ContextMenu(context_menu::Action::Run(Box::new(
            Message::Delete,
        ))));
        assert_eq!(app.tab.doc.atoms, before.atoms);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
    }
}

#[test]
fn an_explicit_source_drag_replaces_view_selection_even_for_the_same_linked_ids() {
    let (mut app, atoms) = selected_view();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(Edit::Move(atoms.clone(), -10., 15.)));
    assert!(app.selected_model_view().is_none());
    assert_eq!(app.tab.selected, atoms);
    assert_ne!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
}

#[test]
fn moving_an_unselected_model_activates_its_own_view_selection_after_commit() {
    let (mut app, atoms) = selected_view();
    let other = app.tab.doc.atoms.last().unwrap().id;
    app.set_selection(vec![other]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(Edit::MoveModelView(
        atoms[0],
        reshiki::document::Point::new(35., 20.),
    )));
    assert_eq!(app.selected_model_view(), Some(atoms[0]));
    assert_eq!(app.tab.selected, atoms);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert!(!app.keyboard_drawing_active());
}

#[test]
fn a_context_menu_on_the_padded_view_outline_keeps_its_view_provenance() {
    let (mut app, atoms) = selected_view();
    let (lo, hi) = models3d::frame(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    let at = reshiki::document::Point::new(lo.x - 12., (lo.y + hi.y) / 2.);
    assert!(crate::canvas::selected_model_at(&app.tab.doc, at, 10.).is_none());
    let _ = app.update(Message::Canvas(Edit::ContextMenu {
        position: iced::Point::new(100., 100.),
        at,
        selected: atoms.clone(),
        hit: vec![],
    }));
    assert_eq!(app.selected_model_view(), Some(atoms[0]));
    assert!(app.selected_bond().is_none());
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Delete);
    assert_eq!(app.tab.doc.atoms, before.atoms);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tab.doc.models[0].display, Display::TwoD);
}

#[test]
fn stale_source_inspector_actions_do_not_edit_the_drawing_from_a_view_selection() {
    use crate::app::inspector::{Action, GroupChoice};
    let (mut app, _) = selected_view();
    let before = app.tab.doc.clone();
    let undo = app.tab.history.undo_frames().count();
    for action in [
        Action::Centroid,
        Action::Attachment(reshiki::attachments::Kind::MultiCenter),
        Action::DepthBonds,
        Action::RingArc,
        Action::StereoGroup(GroupChoice::Absolute),
        Action::RenumberStereoGroups,
    ] {
        let _ = app.update(Message::InspectorAction(action));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.history.undo_frames().count(), undo);
    }
    assert!(app.selected_model_view().is_some());
    assert!(app.model_section().is_some());
    assert!(app.structure_section().is_some());
    let _ = app.properties_panel();
}

#[test]
fn ring_aromaticity_and_display_commands_do_not_edit_a_selected_views_source_ring() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let mut doc = reshiki::rings::Preset::Benzene.document(42., true);
    let placements = doc
        .atoms
        .iter()
        .map(|atom| models3d::Placed {
            id: atom.id,
            xyz: [atom.position.x / 30., atom.position.y / 30., 0.],
        })
        .collect();
    let model = models3d::Model3d::new(&doc, placements, vec![], Default::default());
    doc.models.push(model);
    models3d::set_display(&mut doc, 0, Display::Both);
    app.tab.doc = doc;
    let atom = app.tab.doc.atoms[0].id;
    let _ = app.update(Message::Canvas(Edit::SelectModelView(atom)));
    let before = app.tab.doc.clone();
    for message in [
        Message::ToggleSelectedRing,
        Message::ToggleAromaticRing,
        Message::AromaticDisplay,
    ] {
        let _ = app.update(message);
        assert_eq!(app.tab.doc, before);
        assert!(app.tab.engine_job.is_none());
        assert!(!app.tab.history.can_undo());
    }
}
