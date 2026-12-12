use super::super::Action;
use super::{Lattice, Preset, Structure};
use crate::app::App;
use reshiki::document::{Document, Point};

#[test]
fn crystal_sent_to_a_drawing_keeps_its_cell_after_save_and_reopen() {
    let (mut app, _) = App::new();
    let unrelated = app.tab.doc.add_atom("N", Point::new(100., 0.));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::NaCl));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let bytes = app.tab.doc.file_json().unwrap();
    let mut reopened = Document::from_json(&bytes).unwrap();
    reopened.atoms.retain(|a| a.id != unrelated);
    reshiki::models3d::prune(&mut reopened);
    assert_eq!(reopened.models.len(), 1);
    let model = &reopened.models[0];
    assert!(model.cell.is_some());
    assert_eq!(model.atoms.len(), 8);
    assert!(model.atoms.iter().all(|a| reopened.atom(a.id).is_some()));
}

#[test]
fn cross_boundary_bonds_survive_new_and_linked_periodic_sends() {
    for start_periodic in [true, false] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab_index(app.tab.id).unwrap();
        let mut s = Structure::empty();
        let a = s.add_atom("C", [0.7, 0., 0.], None);
        s.add_atom("C", [9.3, 0., 0.], Some(a));
        let cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
        s.cell = start_periodic.then_some(cell);
        let rotation = [0.5, 0.5, 0.5, 0.5];
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.structure = s;
        studio.camera.rotation = rotation;
        let _ = app.studio3d_action(Action::SendTo2d);
        if !start_periodic {
            app.tab.doc.models[0].size = 250.;
            app.select_tab(tab);
            app.tab.studio3d.as_mut().unwrap().structure.cell = Some(cell);
            let _ = app.studio3d_action(Action::SendTo2d);
        }
        assert!(!app.error, "{}", app.status);
        let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(reopened.models.len(), 1);
        assert!(reopened.bonds.is_empty(), "no diagonal through the cell");
        let model = &reopened.models[0];
        assert_eq!(model.rotation, rotation);
        assert_eq!(model.size, if start_periodic { 190. } else { 250. });
        let crossing = &model.cell.as_ref().unwrap().crossing;
        assert_eq!(crossing.len(), 1);
        assert_eq!(crossing[0].image, [-1, 0, 0]);
        assert_eq!(crossing[0].a, model.atoms[0].id);
        assert_eq!(crossing[0].b, model.atoms[1].id);
    }
}

#[test]
fn periodic_bond_edits_keep_the_original_and_send_a_new_crystal() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab_index(app.tab.id).unwrap();
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let a = s.add_atom("C", [0.; 3], None);
    let b = s.add_atom("C", [1.4, 0., 0.], Some(a));
    s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
    let _ = app.studio3d_action(Action::SendTo2d);
    app.select_tab(tab);
    app.tab
        .studio3d
        .as_mut()
        .unwrap()
        .structure
        .set_bond_order(a, b, 2);
    let _ = app.studio3d_action(Action::SendTo2d);
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.models.len(), 2);
    assert!(reopened.models.iter().all(|m| m.cell.is_some()));
    assert_eq!(
        reopened.bonds.iter().map(|b| b.order).collect::<Vec<_>>(),
        [1, 2]
    );
}
