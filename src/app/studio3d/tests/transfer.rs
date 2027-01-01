use super::super::{Action, persistence::prepare_import};
use super::{Lattice, Preset, Structure, StudioDocument};
use crate::app::App;
use reshiki::document::{Document, Point};

fn two_models(display: reshiki::models3d::Display) -> (Document, [u64; 2], [u64; 2]) {
    use reshiki::models3d::{self, ForceField, Model3d, Placed};
    let (mut doc, first, [c, n]) = crate::canvas::tilt::shown(display);
    let sites = [(c, [0., 0., 0.]), (n, [1.4, 0., 0.])].map(|(id, xyz)| Placed { id, xyz });
    doc.models.push(Model3d::new(
        &doc,
        sites.to_vec(),
        vec![],
        ForceField::Mmff94s,
    ));
    models3d::set_display(&mut doc, 1, display);
    (doc, first, [c, n])
}

#[test]
fn edit_in_3d_explains_invalid_valence_and_allows_retry_on_the_same_sheet() {
    use crate::app::Message;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/transition-state-endpoints/electrocyclic-octatriene.rsk"
    ))
    .unwrap();
    app.tab.doc = doc.clone();
    // The middle drawing has a carbon with five units of valence.
    app.set_selection(vec![9]);
    let _ = app.update(Message::Studio3d(Action::OpenLinkedFromSelection));
    assert!(app.error);
    assert!(
        app.status.contains("C #9")
            && app.status.contains("valence 5")
            && app.status.contains("bonds"),
        "{}",
        app.status
    );
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc, doc);
    assert_eq!(app.tab.selected, [9]);
    assert_eq!(app.strip().count(), 1);
    // The product can still be edited independently.
    app.set_selection(vec![17]);
    let _ = app.update(Message::Studio3d(Action::OpenLinkedFromSelection));
    assert!(!app.error, "{}", app.status);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.structure.atoms[0].source, Some(17));
    assert_eq!(studio.selection, [0]);
}

#[test]
fn a_failed_stale_frame_rebuild_keeps_the_saved_geometry_and_selection() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (mut doc, _, [carbon, nitrogen]) = two_models(reshiki::models3d::Display::Both);
    doc.atom_mut(carbon).unwrap().explicit_h = 5;
    assert!(doc.models[1].is_stale(&doc));
    app.tab.doc = doc.clone();
    app.set_selection(vec![nitrogen]);
    let _ = app.studio3d_action(Action::OpenLinkedModel(carbon));
    assert!(
        app.error && app.status.contains(&format!("C #{carbon}")) && app.status.contains("valence"),
        "{}",
        app.status
    );
    assert_eq!(app.tab.doc, doc);
    assert_eq!(app.tab.selected, [nitrogen]);
    assert_eq!(app.strip().count(), 1);
}

#[test]
fn edit_in_3d_opens_the_right_clicked_model_even_in_a_multi_selection() {
    use crate::{app::Message, canvas::Edit};
    use reshiki::models3d::{self, Display};

    for display in [Display::ThreeD, Display::Both] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let (doc, _, [c, n]) = two_models(display);
        let first = doc.models[0].frame_positions();
        let at = models3d::frame_origin(&doc, &doc.models[1]).unwrap();
        let drawing = app.tab.id;
        app.tab.doc = doc;
        app.set_selection(app.tab.doc.all_ids());
        let _ = app.update(Message::Canvas(Edit::ContextMenu {
            position: iced::Point::new(100., 100.),
            at,
            selected: app.tab.selected.clone(),
            hit: vec![c, n],
        }));
        let edit = app
            .main_context_menu_action("Edit in 3D")
            .expect("3D frame menu");
        let _ = app.update(edit);
        assert!(app.context_menu.is_none());
        let studio = app.tab.studio3d.as_mut().unwrap();
        assert_eq!(studio.structure.atoms[1].element, "N");
        assert_eq!(studio.origin.as_ref().unwrap().tab, drawing);
        studio.selection = vec![1];
        let _ = app.studio3d_action(Action::NudgeSelected([0., 0., 0.5]));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.id, drawing);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(app.tab.doc.models[0].frame_positions(), first);
        assert_eq!(app.tab.doc.models[1].frame_positions()[1][2], 0.5);
        assert_eq!(app.tab.selected, [c, n]);
    }
}

#[test]
fn studio_only_replaces_the_linked_source_when_geometry_changes() {
    use reshiki::models3d::{Display, EncounterComplex};
    for source in [
        "Force-field model (MMFF94s)",
        "From the file",
        "From the drawn metal coordination",
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let (mut doc, _, [c, n]) = two_models(Display::Both);
        let model = &mut doc.models[1];
        if source == "From the file" {
            doc.models[1] = doc.models[1].clone().with_cell(&doc, None, vec![]);
        } else if source == "From the drawn metal coordination" {
            model.coordination_guess = true;
        } else {
            model.encounter = Some(EncounterComplex {
                form: vec![[0, 1]],
                break_: vec![],
                hydrogen_moves: vec![],
                method: reshiki::qcdata::XtbMethod::Gfn2Xtb,
                solvent: None,
                free_energy: false,
            });
        }
        reshiki::models3d::require_version(&mut doc);
        app.tab.doc = doc;
        app.set_selection(vec![c, n]);
        let _ = app.studio3d_action(Action::OpenLinkedModel(c));
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SetRenderStyle(super::super::RenderStyle::Stick));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let label = |app: &App| app.xtb_model_source(&app.tab.doc.models[1]).label;
        assert_eq!(label(&app), source);
        if let Some(complex) = &app.tab.doc.models[1].encounter {
            assert_eq!(complex.form, [[0, 1]]);
        }
        app.select_tab(app.tab_index(studio).unwrap());
        app.tab.studio3d.as_mut().unwrap().selection = vec![1];
        let _ = app.studio3d_action(Action::NudgeSelected([0., 0., 0.5]));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(label(&app), "3D Studio geometry");
        if let Some(complex) = &app.tab.doc.models[1].encounter {
            assert!(complex.form.is_empty());
        }
        app.step_history(false);
        assert_eq!(label(&app), source);
        app.step_history(true);
        assert_eq!(label(&app), "3D Studio geometry");
    }
}

#[test]
fn linked_send_selects_the_updated_model_and_keeps_its_existing_picks() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, [a, _], [c, n]) = two_models(reshiki::models3d::Display::Both);
    app.tab.doc = doc;
    let drawing = app.tab.id;
    let other = app.tab.doc.models[0].clone();
    app.set_selection(vec![c, n]);
    let _ = app.studio3d_action(Action::OpenLinkedModel(c));
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::ToggleStudio);
    assert_eq!(app.tab.id, drawing);

    for edit in [
        None,
        Some(Action::SetRenderStyle(super::super::RenderStyle::Stick)),
        Some(Action::NudgeSelected([0., 0., 0.5])),
    ] {
        let before = app.tab.doc.clone();
        let undo = app.tab.history.undo_frames().count();
        assert!(app.select_model_view(a));
        app.select_tab(app.tab_index(studio).unwrap());
        let changed = edit.is_some();
        let moved = matches!(edit, Some(Action::NudgeSelected(_)));
        if let Some(action) = edit {
            app.tab.studio3d.as_mut().unwrap().selection = vec![1];
            let _ = app.studio3d_action(action);
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.id, drawing);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.selected, [c, n], "{}", app.status);
        assert_eq!(app.selected_model_view(), None);
        assert_eq!(app.selected_model(), Some((vec![c, n], Some(1))));
        assert_eq!(app.tab.doc.models[0], other);
        assert_eq!(
            app.tab.history.undo_frames().count(),
            undo + usize::from(changed)
        );
        if moved {
            app.step_history(false);
            assert_eq!(app.tab.doc, before);
            app.step_history(true);
        }
    }
    assert_eq!(app.tab.doc.models[1].frame_positions()[1][2], 0.5);
    for frame in [false, true] {
        if frame {
            assert!(app.select_model_view(c));
        } else {
            app.set_selection(vec![n]);
        }
        let selected = app.tab.selected.clone();
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.selected, selected);
        assert_eq!(app.selected_model_view(), frame.then_some(c));
    }
}

fn assert_return_visible(app: &App) {
    let (lo, hi) = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let visible = iced::Rectangle::with_size(paper.size());
    for point in [lo, hi] {
        assert!(
            visible.contains(app.tab.camera.screen(point, paper)),
            "{point:?} outside the drawing"
        );
    }
}

#[test]
fn studio_return_reveals_the_existing_pick_without_fitting_both_views() {
    for frame in [true, false] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.viewport = iced::Size::new(800., 600.);
        let (mut doc, _, [c, n]) = two_models(reshiki::models3d::Display::Both);
        doc.models[1].offset.x += 1800.;
        app.tab.doc = doc;
        if frame {
            assert!(app.select_model_view(c));
        } else {
            app.set_selection(vec![n]);
        }
        let selected = app.tab.selected.clone();
        let target = if frame {
            reshiki::models3d::frame(&app.tab.doc, &app.tab.doc.models[1]).unwrap()
        } else {
            reshiki::scene::drawing_selection_bounds(&app.tab.doc, &[n], None).unwrap()
        };
        app.tab.camera.center = Point::new(-2000., -1000.);
        app.tab.camera.zoom = 1.;
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SetRenderStyle(super::super::RenderStyle::Stick));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.selected, selected);
        assert_eq!(app.selected_model_view(), frame.then_some(c));
        assert_eq!(app.tab.camera.zoom, 1.);
        let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
        let visible = iced::Rectangle::with_size(paper.size());
        for point in [target.0, target.1] {
            assert!(
                visible.contains(app.tab.camera.screen(point, paper)),
                "offscreen pick, frame={frame}"
            );
        }
        // A deliberate close-up should survive the return, even if clipped.
        let center = target.0.offset(1., 1.);
        app.tab.camera.center = center;
        app.tab.camera.zoom = 10.;
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.camera.center, center);
        assert_eq!(app.tab.camera.zoom, 10.);
    }
}

#[test]
fn first_flat_update_reveals_the_picked_atom_and_preserves_a_close_up() {
    let (mut app, [a, _, _, _]) = linked_chain();
    app.viewport = iced::Size::new(800., 600.);
    app.set_selection(vec![a]);
    let before = app.tab.doc.clone();
    app.tab.camera.center = Point::new(-2000., -1000.);
    app.tab.camera.zoom = 1.;
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.selected, [a]);
    assert_eq!(app.tab.camera.zoom, 1.);
    assert_return_visible(&app);
    app.step_history(false);
    assert_eq!(app.tab.doc, before);
    app.step_history(true);
    let center = app.tab.doc.atom(a).unwrap().position;
    app.tab.camera.center = center;
    app.tab.camera.zoom = 10.;
    app.select_tab(app.tab_index(studio).unwrap());
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.attach_fragment(Some(4), super::super::structure::FragmentKind::Methyl);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.atoms.len(), 5, "{}", app.status);
    assert_eq!(app.tab.selected, [a]);
    assert_eq!(app.tab.camera.center, center);
    assert_eq!(app.tab.camera.zoom, 10.);
}

#[test]
fn rebuilding_a_linked_model_keeps_a_bond_or_frame_pick_and_reveals_it() {
    use super::super::structure::FragmentKind;
    for frame in [false, true] {
        let (mut app, [a, b, _, _]) = linked_chain();
        app.viewport = iced::Size::new(800., 600.);
        app.set_selection(vec![a]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SendTo2d);
        if frame {
            assert!(app.select_model_view(a));
        } else {
            app.set_selection(vec![a, b]);
            app.tab.selected_bond = Some(((a, b), app.tab.file_epoch));
        }
        let before = app.tab.doc.clone();
        app.tab.camera.center = Point::new(-2000., -1000.);
        app.tab.camera.zoom = 1.;
        app.select_tab(app.tab_index(studio).unwrap());
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        s.attach_fragment(Some(4), FragmentKind::Methyl);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.atoms.len(), 5, "{}", app.status);
        assert_eq!(app.tab.doc.models.len(), 1);
        if frame {
            assert_eq!(app.selected_model_view(), Some(a));
            assert_eq!(app.tab.selected.len(), 5);
        } else {
            assert_eq!(app.selected_bond(), Some((a, b)));
            assert_eq!(app.tab.selected, [a, b]);
        }
        assert_return_visible(&app);
        assert_eq!(app.tab.camera.zoom, 1.);
        app.step_history(false);
        assert_eq!(app.tab.doc, before);
    }
}

#[test]
fn deleting_the_frame_anchor_in_studio_keeps_delete_scoped_to_the_frame() {
    let (mut app, [a, _, _, oxygen]) = linked_chain();
    app.set_selection(vec![a]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.select_model_view(oxygen));
    app.select_tab(app.tab_index(studio).unwrap());
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let site = s
        .atoms
        .iter()
        .position(|atom| atom.source == Some(oxygen))
        .unwrap();
    let mut remove = s.adjacency()[site]
        .iter()
        .copied()
        .filter(|&i| s.atoms[i].element == "H")
        .collect::<Vec<_>>();
    remove.push(site);
    s.delete_atoms(&remove);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.tab.doc.atom(oxygen).is_none(), "{}", app.status);
    assert_eq!(app.selected_model_view(), Some(a));
    let _ = app.update(crate::app::Message::Delete);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert_eq!(
        app.tab.doc.models[0].display,
        reshiki::models3d::Display::TwoD
    );
}

#[test]
fn returning_to_a_different_model_reveals_it_without_zooming_in() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.viewport = iced::Size::new(800., 600.);
    let (doc, [a, _], [c, n]) = two_models(reshiki::models3d::Display::Both);
    app.tab.doc = doc;
    let drawing = app.tab.id;
    let _ = app.studio3d_action(Action::OpenLinkedModel(c));
    let studio = app.tab.id;
    app.select_tab(app.tab_index(drawing).unwrap());
    app.set_selection(vec![a]);
    app.tab.camera.center = Point::new(-2000., -1000.);
    app.tab.camera.zoom = 1.;
    app.select_tab(app.tab_index(studio).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.selected, [c, n]);
    assert_return_visible(&app);
    assert_eq!(app.tab.camera.zoom, 1.);
    let center = app.tab.camera.center;
    app.set_selection(vec![a]);
    app.select_tab(app.tab_index(studio).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.camera.center, center);
}

#[test]
fn standalone_send_reveals_the_copy_beside_a_wide_drawing() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.viewport = iced::Size::new(800., 600.);
    app.tab.camera.zoom = 1.;
    let center = app.tab.camera.center;
    app.tab.doc.add_atom("O", center);
    app.tab.doc.add_atom("N", center.offset(1200., 0.));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Benzene));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_return_visible(&app);
    assert_eq!(app.tab.camera.zoom, 1.);
}

#[test]
fn bridging_hydrogen_keeps_both_bonds_on_new_and_linked_sends() {
    for linked in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab_index(app.tab.id).unwrap();
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        let left = s.add_atom("B", [-1., 0., 0.], None);
        let bridge = s.add_atom("H", [0., 0.8, 0.], Some(left));
        let right = s.add_atom("B", [1., 0., 0.], None);
        s.add_atom("H", [2.2, 0., 0.], Some(right));
        if linked {
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_eq!(app.tab.doc.models[0].hydrogens.len(), 2);
            app.select_tab(tab);
        }
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        s.set_bond_order(bridge, right, 1);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(doc.models.len(), if linked { 2 } else { 1 });
        let model = doc.models.last().unwrap();
        let ids = model.frame_sources();
        let h = ids[bridge].unwrap();
        assert_eq!(doc.atom(h).unwrap().element, "H");
        for neighbor in [left, right] {
            assert_eq!(
                doc.bond_between(h, ids[neighbor].unwrap()).unwrap().1.order,
                1
            );
        }
        assert_eq!(model.hydrogens.len(), 1);
        assert_eq!(ids[3], None);
        assert_eq!(model.hydrogens[0].parent, model.atoms[right].id);
    }
}

#[test]
fn non_single_hydrogen_bonds_keep_their_order_on_new_and_linked_sends() {
    for (order, linked) in [(2, false), (3, true)] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab_index(app.tab.id).unwrap();
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        let h = s.add_atom("H", [0.; 3], None);
        let c = s.add_atom("C", [1., 0., 0.], Some(h));
        if linked {
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_eq!(app.tab.doc.models[0].hydrogens.len(), 1);
            app.select_tab(tab);
        }
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        s.set_bond_order(h, c, order);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), if linked { 2 } else { 1 });
        let model = doc.models.last().unwrap();
        assert!(model.hydrogens.is_empty());
        let ids = model.frame_sources();
        let (_, bond) = doc.bond_between(ids[h].unwrap(), ids[c].unwrap()).unwrap();
        assert_eq!(bond.order, order);
    }
}

#[test]
fn slab_import_preserves_the_readers_benzene_bonds_through_send_to_2d() {
    let mut slab = Structure::preset(Preset::Pt111Slab);
    slab.delete_atoms(&[12, 13]);
    slab.bake_supercell([2, 2, 1]).unwrap();
    let metal_sites = slab.atoms.len();
    // The ring straddles the cell boundary. The reader unwraps it and
    // assigns alternating double bonds before Studio restores Pt contacts.
    for mut atom in Structure::preset(Preset::Benzene).atoms {
        atom.xyz[2] = 10.;
        slab.atoms.push(atom);
    }
    let text = super::super::input::write_extxyz(&slab);
    let (doc, _) = reshiki::crystal::read("xyz", &text).unwrap();
    let reader = Structure::from_document_model(&doc, 0).unwrap();
    let ring = |s: &Structure| {
        let mut bonds = s
            .bonded_images()
            .filter_map(|(b, image)| {
                (b.a >= metal_sites && b.b >= metal_sites).then_some((b.a, b.b, b.order, image))
            })
            .collect::<Vec<_>>();
        bonds.sort_unstable();
        bonds
    };
    let expected = ring(&reader);
    assert_eq!(expected.len(), 12);
    assert_eq!(expected.iter().filter(|b| b.2 == 2).count(), 3);
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let name = "benzene-on-pt.extxyz";
    let _ = app.studio3d_action(Action::ImportedFile(
        app.tab.id,
        prepare_import(name.into(), text).map(Some),
    ));
    let imported = &mut app.tab.studio3d.as_mut().unwrap().structure;
    imported.store_periodic_bonds();
    assert_eq!(ring(imported), expected);
    assert_eq!(imported.total_bond_count(), 240 + 12);
    let _ = app.studio3d_action(Action::SendTo2d);
    let reopened = Structure::from_document_model(&app.tab.doc, 0).unwrap();
    assert_eq!(ring(&reopened), expected);
    assert_eq!(reopened.total_bond_count(), 240 + 12);
}

#[test]
fn primitive_slab_import_restores_missing_self_images_only_once() {
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
    slab.add_atom("Pt", [0.; 3], None);
    for with_co in [false, true] {
        if with_co {
            slab.add_atom("C", [0., 0., 1.86], None);
            slab.add_atom("O", [0., 0., 3.01], None);
        }
        let text = super::super::input::write_extxyz(&slab);
        let (doc, _) = reshiki::crystal::read("xyz", &text).unwrap();
        let mut s = Structure::from_document_model(&doc, 0).unwrap();
        let metal_count = |s: &Structure| {
            s.bonded_images()
                .filter(|(b, _)| b.a == 0 && b.b == 0)
                .count()
        };
        assert_eq!(metal_count(&s), if with_co { 0 } else { 3 });
        let mut direct = s.bonds.clone();
        if with_co {
            direct.iter_mut().find(|b| b.connects(1, 2)).unwrap().order = 3;
        }
        s.restore_imported_metal_contacts();
        assert_eq!(metal_count(&s), 3);
        assert_eq!(s.bonds, direct);
        if with_co {
            let sites = s
                .enumerated_adsorption_sites(1.86, super::super::AdsorbateKind::H, 0.)
                .unwrap();
            assert!(sites.iter().all(|site| site.anchor_atoms == [0]));
            assert!(sites.iter().any(|site| site.occupied));
        }
    }
}

#[test]
fn single_frame_slab_import_recovers_the_metal_network_under_co() {
    use super::super::input::{InputFormat, write_extxyz};
    use super::{ComputeConfig, InputConfig, generate_files};
    let pt = Structure::preset(Preset::Pt111Slab);
    let input = InputConfig {
        format: InputFormat::Vasp,
        ..Default::default()
    };
    let poscar = generate_files(&pt, &input, &ComputeConfig::default())
        .unwrap()
        .remove(0)
        .text;
    for (name, text) in [("pt.extxyz", write_extxyz(&pt)), ("POSCAR", poscar)] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::ImportedFile(
            app.tab.id,
            prepare_import(name.into(), text).map(Some),
        ));
        let studio = app.tab.studio3d.as_mut().unwrap();
        let s = &mut studio.structure;
        assert_eq!(s.atoms.len(), 14, "{}", studio.status);
        s.store_periodic_bonds();
        let metal = s
            .bonded_images()
            .filter(|(b, _)| s.atoms[b.a].element == "Pt" && s.atoms[b.b].element == "Pt");
        assert_eq!(metal.count(), 60, "{name}");
        let co = s
            .bonded_images()
            .find(|(b, _)| {
                matches!(
                    (s.atoms[b.a].element.as_str(), s.atoms[b.b].element.as_str()),
                    ("C", "O") | ("O", "C")
                )
            })
            .unwrap()
            .0;
        assert_eq!(co.order, 2, "1.19 Å C–O follows Auto-bond in {name}");
    }
}

#[test]
fn thin_slab_survives_studio_and_drawing_round_trips() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::NaCl));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.structure.cleave_miller_slab(1, 1, 1, 1, 4.).unwrap();
    let saved = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    assert!(
        StudioDocument::from_json(&saved)
            .unwrap()
            .structure
            .is_slab()
    );
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    let mut reopened = Structure::from_document_model(&doc, 0).unwrap();
    assert!(reopened.is_slab());
    assert_eq!(reopened.total_bond_count(), 12);
    reopened.detect_bonds();
    reopened.store_periodic_bonds();
    assert_eq!(reopened.total_bond_count(), 12);
    assert!(
        reopened
            .bonded_images()
            .all(|(bond, _)| reopened.atoms[bond.a].element != reopened.atoms[bond.b].element)
    );
    reopened.add_vacuum_slab(0, 2.).unwrap();
    assert!(reopened.is_slab());
}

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

#[test]
fn projected_spacing_matches_all_pairs_for_flat_and_rotated_views() {
    use super::super::{Camera3d, transfer::projected_spacing};
    let flat = Camera3d {
        rotation: [1., 0., 0., 0.],
        ..Camera3d::default()
    };
    let chain: Vec<_> = (-50..=50).map(|i| [0., f64::from(i), 0.]).collect();
    let cloud: Vec<_> = (-50..=50)
        .map(|i| {
            let t = f64::from(i);
            [t.cos() * 5., t.sin(), t / 7.]
        })
        .collect();
    let stacked = [[-1., 0., 1.], [1., 0., 0.], [-1., 0., -1.]];
    // Nearest within an unsorted column, then across two columns.
    let aligned = [
        [-8., 0., 0.],
        [0., 2., 0.],
        [0., -3., 0.],
        [0., 2.25, 0.],
        [8., 0., 0.],
    ];
    let mut close = aligned.to_vec();
    close.push([0.1, -3., 0.]);
    for view in [flat, Camera3d::default()] {
        for sites in [
            &[][..],
            &stacked[..1],
            &stacked,
            &chain,
            &cloud,
            &aligned,
            &close,
        ] {
            let mut expected = f64::INFINITY;
            for (i, &site) in sites.iter().enumerate() {
                let [x, y, _] = view.rotate_vec(site);
                for &other in &sites[..i] {
                    let [u, v, _] = view.rotate_vec(other);
                    expected = expected.min((x - u).hypot(y - v));
                }
            }
            assert_eq!(projected_spacing(view, sites), expected as f32);
        }
    }
}

#[test]
fn studio_insert_allocates_after_groups_and_preserves_unrelated_objects() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("O", Point::default());
    let b = doc.add_atom("N", Point::new(90., 0.));
    doc.group_selection(&[a, b]).unwrap();
    let first = doc.next_id();
    let before = doc.clone();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let count = 512usize;
    for i in 0..count {
        s.add_atom("C", [1.5 * i as f64, 0., 0.], i.checked_sub(1));
    }
    s.atoms[1].isotope = Some(13);
    s.cell = Some(Lattice::from_parameters(800., 10., 10., 90., 90., 90.).unwrap());
    s.crossings = Some(Vec::new());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    assert_eq!(doc.groups, before.groups);
    assert_eq!(doc.atoms.len(), count + 2);
    assert_eq!(doc.bonds.len(), count - 1);
    assert_eq!(doc.atom(first + 1).unwrap().isotope, 13);
    assert!(
        doc.models[0]
            .atoms
            .iter()
            .enumerate()
            .all(|(i, atom)| atom.id == first + i as u64)
    );
    assert!(
        doc.bonds
            .iter()
            .enumerate()
            .all(|(i, bond)| bond.connects(first + i as u64, first + i as u64 + 1))
    );
    app.step_history(false);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn large_crystal_keeps_explicit_images_across_frame_reordering_and_atom_deletion() {
    use reshiki::models3d::{Crossing, ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    let placed: Vec<_> = (0..401)
        .map(|i| {
            let x = (i % 20) as f32 * 2.;
            let y = (i / 20) as f32 * 2.;
            Placed {
                id: app.tab.doc.add_atom("C", Point::new(x, y)),
                xyz: [x, y, 0.],
            }
        })
        .collect();
    app.tab.doc.add_bond(placed[0].id, placed[1].id, 1, "plain");
    let edges = vec![
        Crossing {
            order: 1,
            a: placed[0].id,
            b: placed[19].id,
            image: [-1, 0, 0],
        },
        Crossing {
            order: 1,
            a: placed[1].id,
            b: placed[1].id,
            image: [0, 0, 1],
        },
    ];
    let lattice = Lattice::from_parameters(40., 42., 1.5, 90., 90., 90.).unwrap();
    let mut model = Model3d::new(&app.tab.doc, placed, vec![], ForceField::Mmff94s).with_cell(
        &app.tab.doc,
        Some(lattice.to_cell(edges.clone())),
        vec![],
    );
    model.frame_atom_order = (0..401).rev().collect();
    app.tab.doc.models.push(model);
    reshiki::models3d::require_version(&mut app.tab.doc);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.studio3d.as_ref().unwrap();
    let saved = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    let mut s = StudioDocument::from_json(&saved).unwrap().structure;
    assert_eq!(s.crossings, studio.structure.crossings);
    assert_eq!(s.total_bond_count(), 3);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.bonds.len(), 1);
    assert_eq!(doc.models[0].cell.as_ref().unwrap().crossing, edges);

    // Translate the whole crystal, then wrap just the far sites. The
    // original boundary pair now lies together inside the primary cell.
    let mut wrapped = s.clone();
    for atom in &mut wrapped.atoms {
        atom.xyz[0] += 3.;
    }
    wrapped.wrap_into_cell(lattice).unwrap();
    let (direct, remaining) = wrapped.drawing_bonds(
        wrapped.cell,
        |_, atom| atom.xyz,
        |i| wrapped.atoms[i].source,
    );
    assert_eq!(direct.len(), 2);
    assert_eq!(remaining, edges[1..]);

    s.delete_atoms(&[0, 381]);
    let (_, remaining) = s.drawing_bonds(s.cell, |_, atom| atom.xyz, |i| s.atoms[i].source);
    assert_eq!(remaining, edges[1..]);
}

#[test]
fn periodic_import_and_history_switch_models_and_input_formats() {
    use super::super::compute::MlipModel;
    use super::{InputFormat, Studio};
    let mut structure = Structure::preset(Preset::Ethanol);
    structure.enable_default_cell();
    let boxed = Studio::new(None, structure, None, None, [1; 3]);
    let text = StudioDocument::from_studio(&boxed)
        .to_json_pretty()
        .unwrap();
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let name = "boxed.rsk3d.json";
    for (action, periodic) in [
        (
            Action::ImportedFile(app.tab.id, prepare_import(name.into(), text).map(Some)),
            true,
        ),
        (Action::SetPeriodic(false), false),
        (Action::SetMlipModel(MlipModel::OrbMolV2Fp16), false),
        (Action::Undo, true),
        (Action::Redo, false),
    ] {
        let _ = app.studio3d_action(action);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(
            studio.structure.cell.is_some(),
            periodic,
            "{}",
            studio.status
        );
        assert_eq!(
            studio.compute.mlip_model,
            if periodic {
                studio.compute.periodic_mlip_model
            } else {
                studio.compute.molecular_mlip_model
            }
        );
        assert_eq!(
            studio.input.format,
            if periodic {
                InputFormat::Vasp
            } else {
                InputFormat::Gaussian
            }
        );
    }
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().compute.mlip_model,
        MlipModel::OrbMolV2Fp16
    );
}

#[test]
fn native_import_keeps_each_documents_history_and_save_path_separate() {
    use super::Studio;
    use crate::app::Message;
    let salt = Studio::new(None, Structure::preset(Preset::NaCl), None, None, [1; 3]);
    let text = StudioDocument::from_studio(&salt).to_json_pretty().unwrap();
    for background in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let original = app.tab.id;
        app.tab.studio3d.as_mut().unwrap().saved_path = Some("ethanol.rsk3d.json".into());
        let _ = app.studio3d_action(Action::SelectAtomFromList(0));
        let _ = app.studio3d_action(Action::NudgeSelected([0.1, 0., 0.]));
        let edited = app.tab.studio3d.as_ref().unwrap().structure.clone();
        if background {
            app.add_tab();
        }
        let front = app.tab.id;
        let count = app.strip().count();
        let name = "salt.rsk3d.json";
        let imported = Action::ImportedFile(
            original,
            prepare_import(name.into(), text.clone()).map(Some),
        );
        let _ = app.update(Message::Tab(
            original,
            Box::new(Message::Studio3d(imported)),
        ));
        assert_eq!(app.strip().count(), count + 1);
        if background {
            assert_eq!(app.tab.id, front);
            assert!(!app.shown_edited(app.strip().nth(count).unwrap()));
            app.select_tab(count);
        }
        assert_ne!(app.tab.id, original);
        let _ = app.studio3d_action(Action::Undo);
        let opened = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(opened.structure, salt.structure);
        assert_eq!(
            opened.saved_path.as_deref(),
            Some(std::path::Path::new(name))
        );
        assert!(!opened.can_undo() && !opened.is_dirty() && opened.origin.is_none());
        app.select_tab(app.tab_index(original).unwrap());
        let source = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(source.structure, edited);
        assert!(source.can_undo() && source.is_dirty());
        assert_eq!(
            source.saved_path.as_deref(),
            Some(std::path::Path::new("ethanol.rsk3d.json"))
        );
    }
}

#[test]
fn studio_save_suggestions_keep_formula_case_and_counts() {
    let suffix = if cfg!(target_arch = "wasm32") {
        "rsk3d.json"
    } else {
        "rsk3d"
    };
    for (name, stem) in [
        ("C₆H₁₈LuO₃P", "C6H18LuO3P"),
        ("Pt₀₁₂₃₄₅₆₇₈₉", "Pt0123456789"),
        ("Pt(111)", "Pt_111"),
        (" / ", "structure"),
    ] {
        let suggested = App::studio3d_default_filename(name);
        assert_eq!(suggested, format!("{stem}.{suffix}"));
        assert!(super::super::is_studio3d_path(suggested.as_ref()));
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn save_studio_to_disk(app: &mut App) {
    use iced::futures::StreamExt;
    let task = app.save_studio3d_document(false, None);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn studio_appearance_survives_save_reopen_and_send_to_drawing() {
    use super::super::RenderStyle;
    use reshiki::models3d::{Look, Style};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalyst-A.rsk3d");
    let studio = super::Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let original = StudioDocument::from_studio(&studio)
        .to_json_pretty()
        .unwrap();
    std::fs::write(&path, &original).unwrap();
    let (mut app, _) = App::new();
    app.open_studio3d_from_file(path.clone(), original);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().suggested_filename(),
        "catalyst-A.rsk3d"
    );
    let _ = app.studio3d_action(Action::SetRenderStyle(RenderStyle::Stick));
    let _ = app.studio3d_action(Action::ToggleLook);
    save_studio_to_disk(&mut app).await;
    assert!(!app.dirty());
    let (mut reopened, _) = App::new();
    reopened.open_studio3d_from_file(path.clone(), std::fs::read_to_string(&path).unwrap());
    assert!(!reopened.dirty());
    let _ = reopened.studio3d_action(Action::SendTo2d);
    let model = &reopened.tab.doc.models[0];
    assert_eq!(model.style, Style::Stick);
    assert_eq!(model.look, Look::Glossy);
}

#[test]
fn studio_appearance_edits_have_distinct_undo_steps_without_geometry_edits() {
    use super::super::{Look, RenderStyle};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Caffeine));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.mark_saved();
    let geometry = studio.geometry_state_id;
    let revision = app.tab.revision;
    let _ = app.studio3d_action(Action::SetRenderStyle(RenderStyle::BallAndStick));
    assert!(!app.dirty());
    let _ = app.studio3d_action(Action::SetRenderStyle(RenderStyle::Stick));
    assert!(app.dirty());
    assert_ne!(app.tab.revision, revision);
    let _ = app.studio3d_action(Action::SetRenderStyle(RenderStyle::Stick));
    let _ = app.studio3d_action(Action::ToggleLook);
    let _ = app.studio3d_action(Action::Undo);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.look, Look::Flat);
    assert_eq!(studio.render_style, RenderStyle::Stick);
    assert!(app.dirty());
    let _ = app.studio3d_action(Action::Undo);
    assert!(!app.dirty());
    let _ = app.studio3d_action(Action::Redo);
    let _ = app.studio3d_action(Action::Redo);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.look, Look::Glossy);
    assert_eq!(studio.render_style, RenderStyle::Stick);
    assert_eq!(studio.geometry_state_id, geometry);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn studio_save_protects_external_edits_and_refreshes_its_baseline() {
    use super::super::InputField;
    use crate::app::Pending;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ethanol.rsk3d");
    let studio = super::Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let original = StudioDocument::from_studio(&studio)
        .to_json_pretty()
        .unwrap();
    let (mut app, _) = App::new();
    std::fs::write(&path, &original).unwrap();
    app.open_studio3d_from_file(path.clone(), original.clone());
    let id = app.tab.id;
    let _ = app.studio3d_action(Action::InputField(InputField::Method, "PBE0".into()));
    assert!(app.dirty());
    let external = original.replace("Ethanol", "External edit");
    assert_ne!(external, original);
    std::fs::write(&path, &external).unwrap();
    app.pending = Some(Pending::CloseTab(id));
    save_studio_to_disk(&mut app).await;
    assert!(
        app.status.contains("File changed on disk"),
        "{}",
        app.status
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
    assert!(app.pending.is_none() && app.dirty());
    assert_eq!(app.tab.id, id);
    assert!(
        app.tab
            .studio3d
            .as_ref()
            .unwrap()
            .status
            .contains("Save As")
    );
    std::fs::write(&path, original).unwrap();
    for method in ["PBE0", "B3LYP"] {
        let _ = app.studio3d_action(Action::InputField(InputField::Method, method.into()));
        save_studio_to_disk(&mut app).await;
        assert!(!app.dirty());
        assert!(std::fs::read_to_string(&path).unwrap().contains(method));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn studio_save_reuses_the_exact_opened_path_for_both_suffixes() {
    for name in [
        "Lu corrected studio.rsk3d",
        "Lu corrected studio.rsk3d.json",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        let (mut app, _) = App::new();
        let studio =
            super::Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let text = StudioDocument::from_studio(&studio)
            .to_json_pretty()
            .unwrap();
        let super::super::persistence::StudioImport::Native {
            path: opened, text, ..
        } = prepare_import(path.clone(), text).unwrap()
        else {
            panic!("Expected a native Studio document");
        };
        app.open_studio3d_from_file(opened, text);
        assert_eq!(app.tab.display_path(), Some(path.as_path()));
        save_studio_to_disk(&mut app).await;
        let saved = std::fs::read_to_string(&path).unwrap();
        StudioDocument::from_json(&saved).unwrap();
        assert_eq!(app.tab.display_path(), Some(path.as_path()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reopening_a_studio_path_reuses_the_unsaved_tab() {
    use super::Studio;
    use crate::app::Message;
    let (mut app, _) = App::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("salt.rsk3d.json");
    let alias = dir.path().join("nested/../salt.rsk3d.json");
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    let salt = Studio::new(None, Structure::preset(Preset::NaCl), None, None, [1; 3]);
    let text = StudioDocument::from_studio(&salt).to_json_pretty().unwrap();
    std::fs::write(&path, &text).unwrap();
    app.open_studio3d_from_file(path.clone(), text.clone());
    assert_eq!(app.tab.name(), "salt.rsk3d.json");
    assert_eq!(app.tab.display_path(), Some(path.as_path()));
    assert_eq!(
        app.title(),
        format!("salt.rsk3d.json — {} 3D", crate::branding::NAME)
    );
    let original = app.tab.id;
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::NudgeSelected([0.25, 0., 0.]));
    let edited = app.tab.studio3d.as_ref().unwrap().structure.clone();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let other = app.tab.id;
    let count = app.strip().count();
    let import = Action::ImportedFile(other, prepare_import(alias.clone(), text.clone()).map(Some));
    let _ = app.update(Message::Studio3d(import.clone()));
    assert_eq!(app.strip().count(), count);
    assert_eq!(app.tab.id, original);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, edited);
    app.add_tab();
    let front = app.tab.id;
    let _ = app.update(Message::Tab(other, Box::new(Message::Studio3d(import))));
    assert_eq!(app.tab.id, front);
    app.open_studio3d_from_file(alias, text);
    assert_eq!(app.strip().count(), count + 1);
    assert_eq!(app.tab.id, original);
    let s = app.tab.studio3d.as_ref().unwrap();
    assert!(s.is_dirty() && s.can_undo());
    assert_eq!(s.structure, edited);
    assert_eq!(
        app.title(),
        format!("salt.rsk3d.json • — {} 3D", crate::branding::NAME)
    );
}

#[test]
fn invalid_trajectory_geometry_preserves_the_open_document() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute_job.start();
    let before = studio.structure.clone();
    for (name, comment, atom) in [
        ("broken.XYZ", "", "H NaN 0 0"),
        ("broken.extxyz", "", "H 0 inf 0"),
        ("broken.xyz", "", "H 0 0 -inf"),
        (
            "broken.ExtXYZ",
            "Lattice=\"inf 0 0 0 5 0 0 0 5\"",
            "H 0 0 0",
        ),
        (
            "broken.extxyz",
            "Properties=species:S:1:pos:R:3:forces:R:3",
            "H 0 0 0 1 NaN 0",
        ),
    ] {
        let text = format!("1\nfirst\nH 0 0 0\n1\n{comment}\n{atom}\n");
        let _ = app.studio3d_action(Action::ImportedFile(
            app.tab.id,
            prepare_import(name.into(), text).map(Some),
        ));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(
            studio.status.contains("frame 2") && studio.status.contains(name),
            "{}: {comment} {atom}",
            studio.status
        );
        assert_eq!(studio.structure, before);
        assert!(studio.compute_job.running() && studio.compute_result.is_none());
    }
}

#[test]
fn studio_rejects_an_oversized_xyz_before_decoding_coordinates() {
    use reshiki::qcread::MAX_FILE_BYTES;
    let bytes = vec![0; MAX_FILE_BYTES + 1];
    let error = prepare_import("huge.ExtXYZ".into(), bytes).unwrap_err();
    assert!(
        error.contains("huge.ExtXYZ") && error.contains("MiB XYZ file limit"),
        "{error}"
    );
}

#[test]
fn rejected_trajectory_does_not_replace_the_active_structure_or_cancel_computation() {
    use reshiki::qcdata::MAX_FRAMES;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.compute_job.start();
    let before = studio.structure.clone();
    let state = studio.state_id;
    let name = "long.ExtXYZ";
    let text = "1\n\nH 0 0 0\n".repeat(MAX_FRAMES + 1);
    let _ = app.studio3d_action(Action::ImportedFile(
        app.tab.id,
        prepare_import(name.into(), text).map(Some),
    ));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(
        studio.status.contains(name)
            && studio
                .status
                .contains(&format!("at most {MAX_FRAMES} frames")),
        "{}",
        studio.status
    );
    assert_eq!(studio.structure, before);
    assert_eq!(studio.state_id, state);
    assert!(studio.compute_job.running() && studio.compute_result.is_none());
}

#[test]
fn xyz_import_preserves_isotopes_in_single_frames_and_trajectories() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let frame = "2\nheavy water fragment\nD 0 0 0\n18O 0 0 0.97\n";
    for (name, count) in [("heavy.XYZ", 2), ("heavy.extxyz", 1)] {
        let _ = app.studio3d_action(Action::ImportedFile(
            app.tab.id,
            prepare_import(name.into(), frame.repeat(count)).map(Some),
        ));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.structure.name, name, "{}", studio.status);
        let out = studio.structure.to_qc_frame(0, 2).unwrap();
        assert_eq!(out.isotopes, [2, 18]);
        assert_eq!(
            studio.compute_result.as_ref().map(|r| r.frames.len()),
            (count > 1).then_some(count)
        );
    }
}

#[test]
fn corrupt_studio_import_reports_to_the_originating_tab() {
    use crate::app::Message;
    for background in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let source = app.tab.id;
        if background {
            app.add_tab();
        }
        let front = app.tab.id;
        let count = app.strip().count();
        let name = "broken.rsk3d.json";
        let import = Action::ImportedFile(source, prepare_import(name.into(), "{broken").map(Some));
        let _ = app.update(Message::Tab(source, Box::new(Message::Studio3d(import))));
        assert_eq!(app.tab.id, front);
        assert_eq!(app.strip().count(), count);
        let tab = app.strip().find(|t| t.id == source).unwrap();
        let status = &tab.studio3d.as_ref().unwrap().status;
        assert!(
            status.contains("Could not read") && status.contains(name),
            "{status}"
        );
    }
}

#[tokio::test]
async fn studio_shows_file_open_errors_until_dismissal_or_success() {
    use crate::app::{Message, drawing_polish_qa::Ui, files::prepare_contents};
    let (mut app, _) = App::new();
    app.recovered.clear();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let original = app.tab.id;
    let saved = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .to_recovery_json()
        .unwrap();
    let mut ui = Ui::with_backend(iced::Size::new(1024., 700.), false, Some("tiny-skia")).await;
    let visible = |ui: &mut Ui, app: &App| {
        ui.semantics(app)
            .nodes
            .iter()
            .any(|node| node.id == "file-feedback-action")
    };
    for dismiss in [true, false] {
        let failed = prepare_contents("bad.rsk3d.json".into(), Ok(b"{bad".to_vec())).await;
        let _ = app.update(Message::FilePrepared(failed));
        assert_eq!(app.tab.id, original);
        assert!(app.error && visible(&mut ui, &app));
        if dismiss {
            ui.activate(&mut app, "file-feedback-dismiss");
            assert!(!visible(&mut ui, &app));
        }
    }
    let opened = prepare_contents("good.rsk3d.json".into(), Ok(saved.into_bytes())).await;
    let _ = app.update(Message::FilePrepared(opened));
    assert_ne!(app.tab.id, original);
    assert!(!app.error && app.file_feedback.is_none());

    let failed = prepare_contents("bad.rsk3d.json".into(), Ok(b"{bad".to_vec())).await;
    let _ = app.update(Message::FilePrepared(failed));
    assert!(visible(&mut ui, &app));
    let _ = app.studio3d_action(Action::ImportedFile(
        app.tab.id,
        prepare_import(
            "import.rsk3d.json".into(),
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .to_recovery_json()
                .unwrap(),
        )
        .map(Some),
    ));
    assert_eq!(app.tab.name(), "import.rsk3d.json");
    assert!(!app.error && app.file_feedback.is_none());
}

#[test]
fn trajectory_energy_difference_requires_both_measurements() {
    for (first, next, expected) in [
        ("", "energy=-12", None),
        ("energy=-12", "", None),
        ("", "", None),
        ("energy=-12", "energy=-12", Some(0.)),
        ("energy=-12", "energy=-13", Some(-1.)),
    ] {
        let text = format!(
            "1\n{first}\nH 0 0 0\n1\n{next} Properties=species:S:1:pos:R:3:forces:R:3\nH 1 0 0 0 0 0.5\n"
        );
        let (_, frames) = Structure::parse_multiframe_xyz("step.xyz", &text)
            .unwrap()
            .unwrap();
        assert_eq!(frames[1].delta_e_ev, expected);
        assert_eq!(frames[1].energy_change_label(3) == "—", expected.is_none());
        assert_eq!(frames[1].fmax_ev_a, Some(0.5));
        assert_eq!(frames[1].energy_ev.is_some(), !next.is_empty());
    }
}

#[test]
fn trajectory_retains_explicit_isotopes_through_studio_save() {
    let text = "2\nframe 1\n13C 0 0 0\nD 1.1 0 0\n2\nframe 2\n13C 0 0 0\nD 1.2 0 0\n";
    let (s, frames) = Structure::parse_multiframe_xyz("isotopes.xyz", text)
        .unwrap()
        .unwrap();
    assert_eq!(frames.len(), 2);
    let tab = super::Studio::new(None, s, None, None, [1; 3]);
    let json = StudioDocument::from_studio(&tab).to_json_pretty().unwrap();
    let s = StudioDocument::from_json(&json).unwrap().structure;
    let out = s.to_qc_frame(0, 2).unwrap();
    assert_eq!(out.numbers, [6, 1]);
    assert_eq!(out.isotopes, [13, 2]);
}

#[test]
fn edit_in_3d_resumes_the_matching_molecule_after_its_index_changes() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, first, second) = two_models(reshiki::models3d::Display::Both);
    app.tab.doc = doc;
    let drawing = app.tab.id;
    let mut studios = vec![];
    for ids in [first, second] {
        app.set_selection(ids.to_vec());
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert!(app.active_is_studio3d());
        studios.push(app.tab.id);
        app.select_tab(app.tab_index(drawing).unwrap());
    }
    assert_ne!(studios[0], studios[1]);
    app.tab.doc.models.remove(0);
    app.set_selection(second.to_vec());
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(app.tab.id, studios[1]);
    assert_eq!(app.strip().count(), 3);
    // Check the live drawing even when a source with the same IDs is open.
    app.select_tab(app.tab_index(drawing).unwrap());
    app.tab.doc.atom_mut(second[1]).unwrap().charge = 1;
    app.set_selection(second.to_vec());
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert!(app.active_is_studio3d());
    assert!(!studios.contains(&app.tab.id));
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.atoms[1].charge,
        1
    );
}

#[test]
fn header_switch_follows_the_linked_pair_even_after_visiting_another_pair() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let pair = |app: &mut App| {
        let drawing = app.tab.id;
        let atom = app.tab.doc.add_atom("O", Point::default());
        app.set_selection(vec![atom]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert!(app.active_is_studio3d());
        (drawing, app.tab.id)
    };
    let (drawing_a, studio_a) = pair(&mut app);
    app.add_tab();
    let (drawing_b, studio_b) = pair(&mut app);
    for (previous, from, expected) in [
        (studio_b, drawing_a, studio_a),
        (drawing_b, studio_a, drawing_a),
        (studio_a, drawing_b, studio_b),
        (drawing_a, studio_b, drawing_b),
    ] {
        app.select_tab(app.tab_index(previous).unwrap());
        app.select_tab(app.tab_index(from).unwrap());
        let _ = app.studio3d_action(Action::ToggleStudio);
        assert_eq!(app.tab.id, expected);
        assert_eq!(app.strip().count(), 4);
    }
    app.select_tab(app.tab_index(drawing_a).unwrap());
    app.tab.file_epoch += 1;
    app.select_tab(app.tab_index(studio_b).unwrap());
    app.select_tab(app.tab_index(drawing_a).unwrap());
    let _ = app.studio3d_action(Action::ToggleStudio);
    assert_eq!(
        app.tab.id, studio_b,
        "a replaced drawing has no matching Studio"
    );
}

#[test]
fn missing_source_never_inserts_into_an_unrelated_drawing() {
    for closed in [true, false] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SendTo2d);
        let source = app.tab.id;
        app.add_tab();
        let other = app.tab.id;
        app.tab.doc.add_atom("Br", Point::default());
        let untouched = app.tab.doc.clone();
        app.select_tab(app.tab_index(studio).unwrap());
        if closed {
            app.tabs.background.retain(|tab| tab.id != source);
        } else {
            let tab = app
                .tabs
                .background
                .iter_mut()
                .find(|tab| tab.id == source)
                .unwrap();
            tab.file_epoch += 1;
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(app.status.contains("new drawing"), "{}", app.status);
        if !closed {
            assert!(!app.status.contains("no longer open"), "{}", app.status);
        }
        assert_ne!(app.tab.id, other);
        assert_ne!(app.tab.id, source);
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(
            app.strip().find(|tab| tab.id == other).unwrap().doc,
            untouched
        );
    }
}

#[test]
fn linked_update_preserves_stereo_when_the_drawing_cannot_be_sanitized() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    // An unfinished drawing with five bonds to carbon cannot be checked for stereo.
    let carbon = doc.add_atom("C", Point::default());
    let mut placed = vec![Placed {
        id: carbon,
        xyz: [0.; 3],
    }];
    for i in 0..5 {
        let angle = i as f32 * std::f32::consts::TAU / 5.;
        let (x, y) = angle.sin_cos();
        let id = doc.add_atom("F", Point::new(x * 28., y * 28.));
        doc.add_bond(carbon, id, 1, if i == 0 { "wedge" } else { "plain" });
        placed.push(Placed {
            id,
            xyz: [x, y, 0.],
        });
    }
    let model = Model3d::new(doc, placed, vec![], ForceField::Mmff94s);
    doc.models.push(model.clone());
    reshiki::models3d::require_version(doc);
    let drawing = doc.clone();
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.atoms[1].xyz[2] = 0.7;
    let frame = s.to_qc_frame(0, 2).unwrap();
    assert!(reshiki::science::stereo_changes(&drawing, &frame.drawing_atoms, &frame).is_err());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.models[0], model);
    assert!(app.status.contains("stereo"), "{}", app.status);
}

#[test]
fn linked_diene_prior_mismatch_cannot_hide_an_unreadable_second_bond() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    // Draw both alkenes cis. In the imported model the first is already trans.
    let drawing = [
        [-0.7, 1.2, 0.],
        [0., 0., 0.],
        [1.34, 0., 0.],
        [2.04, 1.2, 0.],
        [3.38, 1.2, 0.],
        [4.08, 0., 0.],
    ];
    let ids = drawing.map(|[x, y, _]| doc.add_atom("C", Point::new(28. * x, -28. * y)));
    for (pair, order) in ids.windows(2).zip([1, 2, 1, 2, 1]) {
        doc.add_bond(pair[0], pair[1], order, "plain");
    }
    let mut coords = drawing;
    coords[0][1] = -1.2;
    let placed = ids
        .into_iter()
        .zip(coords)
        .map(|(id, xyz)| Placed { id, xyz })
        .collect();
    let model = Model3d::new(doc, placed, vec![], ForceField::Mmff94s);
    doc.models.push(model.clone());
    reshiki::models3d::require_version(doc);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.atoms
        .iter_mut()
        .find(|a| a.source == Some(ids[5]))
        .unwrap()
        .xyz = [4.88, 1.2, 0.];
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 2, "{}", app.status);
    assert_eq!(app.tab.doc.models[0], model);
    assert!(app.status.contains("Could not verify stereochemistry"));
    assert!(
        app.tab.doc.models[1]
            .atoms
            .iter()
            .any(|atom| atom.xyz == [4.88, 1.2, 0.])
    );
}

#[test]
fn linked_alkene_flip_or_unreadable_geometry_keeps_the_drawn_isomer() {
    use reshiki::attachments::{self, Kind};
    use reshiki::models3d::{ForceField, Model3d, Placed};
    for (coordinated, y) in [
        (false, -1.),
        (false, 0.),
        (true, -1.),
        (true, 0.),
        (true, 1.2),
    ] {
        let (mut app, _) = App::new();
        let doc = &mut app.tab.doc;
        let coords = [
            [-1.5, 1., 0.],
            [-0.67, 0., 0.],
            [0.67, 0., 0.],
            [1.5, 1., 0.],
        ];
        let ids = coords.map(|[x, y, _]| doc.add_atom("C", Point::new(x * 28., -y * 28.)));
        doc.add_bond(ids[0], ids[1], 1, "plain");
        doc.add_bond(ids[2], ids[1], 2, "plain");
        doc.add_bond(ids[2], ids[3], 1, "plain");
        let mut placed: Vec<_> = ids
            .into_iter()
            .zip(coords)
            .rev()
            .map(|(id, xyz)| Placed { id, xyz })
            .collect();
        if coordinated {
            // An η²-alkene still has a drawn cis geometry without stereo tags.
            let metal = doc.add_atom("Fe", Point::new(0., 48.));
            let anchor = attachments::add(doc, &ids[1..3], Kind::MultiCenter).unwrap();
            doc.add_bond(anchor, metal, reshiki::bonds::DATIVE, "plain");
            placed.push(Placed {
                id: metal,
                xyz: [0., 0., 2.],
            });
        }
        let model = Model3d::new(doc, placed, vec![], ForceField::Mmff94s);
        doc.models.push(model.clone());
        reshiki::models3d::require_version(doc);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        s.atoms
            .iter_mut()
            .find(|a| a.source == Some(ids[0]))
            .unwrap()
            .xyz[1] = y;
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        if y > 0. {
            assert_eq!(app.tab.doc.models.len(), 1);
            assert_ne!(
                app.tab.doc.models[0].frame_positions(),
                model.frame_positions()
            );
        } else {
            assert_eq!(
                app.tab.doc.models.len(),
                2,
                "coordinated={coordinated}, y={y}"
            );
            assert_eq!(app.tab.doc.models[0], model);
        }
    }
}

#[test]
fn stereo_on_the_multicenter_contact_preserves_the_source_model() {
    use reshiki::attachments::{self, Kind};
    use reshiki::models3d::{ForceField, Model3d, Placed};

    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let atoms = [
        ("C", [-0.7, 0., 0.]),
        ("C", [0.7, 0., 0.]),
        ("Fe", [0., 2., 0.]),
    ];
    let placed = atoms.map(|(element, xyz)| Placed {
        id: doc.add_atom(element, Point::new(xyz[0] * 28., xyz[1] * 28.)),
        xyz,
    });
    let pair = [placed[0].id, placed[1].id];
    doc.add_bond(pair[0], pair[1], 1, "plain");
    let anchor = attachments::add(doc, &pair, Kind::MultiCenter).unwrap();
    doc.add_bond(anchor, placed[2].id, 1, "wedge");
    let original = Model3d::new(doc, placed.to_vec(), vec![], ForceField::Mmff94s);
    doc.models.push(original.clone());
    reshiki::models3d::require_version(doc);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    app.tab.studio3d.as_mut().unwrap().structure.atoms[2].xyz[2] += 0.1;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 2, "{}", app.status);
    assert_eq!(app.tab.doc.models[0], original);
    assert!(app.status.contains("Could not verify stereochemistry"));
}

#[test]
fn linked_rotation_updates_in_place_but_inversion_preserves_drawn_stereo() {
    check_linked_rotation_and_inversion(false);
}

#[test]
fn stereo_on_a_coordinated_ligand_survives_rotation_and_detects_inversion() {
    check_linked_rotation_and_inversion(true);
}

fn check_linked_rotation_and_inversion(coordinated: bool) {
    use reshiki::attachments::{self, Kind};
    use reshiki::models3d::{ForceField, Model3d, Placed};
    use reshiki::science::{StereoChange, stereo_changes_strict};

    let fourth = if coordinated { "C" } else { "I" };
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let carbon = doc.add_atom("C", Point::default());
    let mut placed = vec![Placed {
        id: carbon,
        xyz: [0.; 3],
    }];
    for (element, display, x, y, xyz) in [
        ("F", "wedge", -18., -32., [0., 0.8, 1.1]),
        ("Cl", "hash", 18., -32., [0., 1., -1.4]),
        ("Br", "plain", -31., 18., [-1.6, -1.1, 0.]),
        (fourth, "plain", 31., 18., [1.7, -1.2, 0.]),
    ] {
        let id = doc.add_atom(element, Point::new(x, y));
        doc.add_bond(carbon, id, 1, display);
        placed.push(Placed { id, xyz });
    }
    if coordinated {
        // A stereocenter next to the coordinated alkene is defined entirely
        // by physical atoms. The attachment point has no 3D position.
        let inner = placed[4].id;
        let outer = doc.add_atom("C", Point::new(62., 0.));
        doc.add_bond(inner, outer, 2, "plain");
        let anchor = attachments::add(doc, &[inner, outer], Kind::MultiCenter).unwrap();
        let metal = doc.add_atom("Fe", Point::new(55., 48.));
        doc.add_bond(anchor, metal, 1, "plain");
        placed.push(Placed {
            id: outer,
            xyz: [2.9, -0.5, 0.],
        });
        placed.push(Placed {
            id: metal,
            xyz: [2.3, -0.85, 2.],
        });
    }
    doc.models
        .push(Model3d::new(doc, placed, vec![], ForceField::Mmff94s));
    reshiki::models3d::require_version(doc);
    let drawing = doc.clone();
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.rotate_atoms(&(0..s.atoms.len()).collect::<Vec<_>>(), [1., 2., 3.], 117.);
    let mult = s.recommended_multiplicity();
    let rotated = s.to_qc_frame(0, mult).unwrap();
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    assert_eq!(app.tab.doc.bonds, drawing.bonds);
    assert!(
        stereo_changes_strict(&drawing, &rotated.drawing_atoms, &rotated)
            .unwrap()
            .is_empty()
    );
    let original = app.tab.doc.models[0].clone();
    assert_ne!(
        original.frame_positions(),
        drawing.models[0].frame_positions()
    );

    app.select_tab(app.tab_index(tab).unwrap());
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::InvertStereocenter);
    let inverted = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .structure
        .to_qc_frame(0, mult)
        .unwrap();
    assert_eq!(
        stereo_changes_strict(&drawing, &inverted.drawing_atoms, &inverted).unwrap(),
        [StereoChange::Centre {
            atom: carbon,
            inverted: true
        }]
    );
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.models.len(), 2);
    assert_eq!(reopened.models[0], original);
    assert!(reopened.bonds.starts_with(&drawing.bonds));
    assert_eq!(
        reopened.models[1].frame_positions(),
        inverted
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect::<Vec<_>>()
    );
}

#[test]
fn replacing_a_linked_atom_with_the_same_element_preserves_the_original_model() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab_index(app.tab.id).unwrap();
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let first = s.add_atom("C", [0.; 3], None);
    s.add_atom("C", [1.54, 0., 0.], Some(first));
    let _ = app.studio3d_action(Action::SendTo2d);
    let original = app.tab.doc.models[0].clone();
    let ids = original.frame_sources();

    // The element sequence is still C,C, but neither slot has its original atom.
    app.select_tab(tab);
    app.tab.studio3d.as_mut().unwrap().selection = vec![first];
    let _ = app.studio3d_action(Action::DeleteSelected);
    app.tab.studio3d.as_mut().unwrap().selection = vec![0];
    let _ = app.studio3d_action(Action::DuplicateSelected);
    let _ = app.studio3d_action(Action::SetAtomCharge(1));
    let _ = app.studio3d_action(Action::SendTo2d);

    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 2, "{}", app.status);
    assert_eq!(doc.models[0], original);
    assert!(doc.bond_between(ids[0].unwrap(), ids[1].unwrap()).is_some());
    assert_eq!(doc.atom(ids[1].unwrap()).unwrap().charge, 0);
    let copy = doc.models[1].frame_sources();
    assert_eq!(doc.atom(copy[1].unwrap()).unwrap().charge, 1);

    app.select_tab(tab);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.models[1].frame_sources(), copy);
}

#[test]
fn linked_update_preserves_newer_drawing_edits_in_both_model_types() {
    for (preset, move_atom) in [
        (Preset::Ethanol, false),
        (Preset::NaCl, false),
        (Preset::Ethanol, true),
        (Preset::NaCl, true),
    ] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(preset));
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SendTo2d);
        let source = app.tab.id;
        let atom = app.tab.doc.models[0].frame_sources()[0].unwrap();
        if move_atom {
            app.tab.doc.models[0].atoms[0].xyz[0] += 0.1;
        } else {
            app.tab.doc.atom_mut(atom).unwrap().charge += 1;
        }
        let charge = app.tab.doc.atom(atom).unwrap().charge;
        let model = app.tab.doc.models[0].clone();
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.id, source);
        assert_eq!(app.tab.doc.atom(atom).unwrap().charge, charge);
        assert_eq!(app.tab.doc.models[0], model);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert!(app.status.contains("separate"), "{}", app.status);
        let bounds = |index: usize| {
            reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.doc.models[index].linked_atoms)
                .unwrap()
        };
        assert!(bounds(0).1.x < bounds(1).0.x);
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(app.tab.doc.models[0], model);
    }
}

#[test]
fn one_isotope_edit_retires_bulk_symmetry_and_undo_restores_it() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Silicon));
    let group = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .structure
        .space_group
        .clone();
    for action in [
        Action::SelectAtomFromList(0),
        Action::SetAtomIsotopeInput("29".into()),
        Action::ApplyAtomProperties,
    ] {
        let _ = app.studio3d_action(action);
    }
    let s = &app.tab.studio3d.as_ref().unwrap().structure;
    assert_eq!(s.atoms[0].isotope, Some(29));
    assert_eq!(s.space_group.as_deref(), Some("P1 (modified)"));
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.space_group,
        group
    );
}

#[test]
fn background_coordinate_import_needs_recovery_and_prompts_before_close() {
    use crate::app::{Message, Pending, tabs};
    for linked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = App::new();
        app.tabs.recovery_root = Some(dir.path().into());
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let source = app.tab.id;
        if linked {
            let _ = app.studio3d_action(Action::SendTo2d);
        } else {
            app.tab.studio3d.as_mut().unwrap().saved_path =
                Some(dir.path().join("ethanol.rsk3d.json"));
        }
        app.add_tab();
        let front = app.tab.id;
        let count = app.strip().count();
        let import = Action::ImportedFile(
            source,
            prepare_import("h2.xyz".into(), "2\nH2\nH 0 0 0\nH 0 0 0.74\n").map(Some),
        );
        let _ = app.update(Message::Tab(source, Box::new(Message::Studio3d(import))));
        assert_eq!(app.tab.id, front);
        let imported = app.strip().nth(count).unwrap();
        assert!(imported.dirty());
        assert!(app.shown_edited(imported));
        assert!(app.needs_draft(imported));
        let id = imported.id;
        let _ = app.update(Message::Tabs(tabs::Action::Close(Some(id))));
        assert_eq!(app.tab.id, id);
        assert!(matches!(app.pending, Some(Pending::CloseTab(tab)) if tab == id));
    }
}

#[test]
fn coordinate_import_and_preset_leave_saved_studio_identity_intact() {
    use crate::app::Message;
    let salt = super::Studio::new(None, Structure::preset(Preset::NaCl), None, None, [1; 3]);
    let text = StudioDocument::from_studio(&salt).to_json_pretty().unwrap();
    for (preset, background) in [(false, false), (false, true), (true, false)] {
        let (mut app, _) = App::new();
        let path = std::path::PathBuf::from("salt.rsk3d.json");
        app.open_studio3d_from_file(path.clone(), text.clone());
        let original = app.tab.id;
        if background {
            app.add_tab();
        }
        let front = app.tab.id;
        let count = app.strip().count();
        if preset {
            let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        } else {
            let import = Action::ImportedFile(
                original,
                prepare_import(
                    "water.xyz".into(),
                    "3\nwater\nO 0 0 0\nD 0.96 0 0\nH -0.24 0.93 0\n",
                )
                .map(Some),
            );
            let _ = app.update(Message::Tab(original, Box::new(Message::Studio3d(import))));
        }
        assert_eq!(app.strip().count(), count + 1);
        if background {
            assert_eq!(app.tab.id, front);
            app.select_tab(count);
        }
        assert_ne!(app.tab.id, original);
        let opened = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(opened.is_dirty(), !preset);
        assert!(!opened.can_undo());
        assert!(opened.saved_path.is_none());
        if !preset {
            assert!(
                opened
                    .structure
                    .atoms
                    .iter()
                    .any(|a| a.display_symbol() == "D")
            );
        }
        let _ = app.studio3d_action(Action::Undo);
        app.open_studio3d_from_file(path.clone(), text.clone());
        assert_eq!(app.tab.id, original);
        assert_eq!(app.tab.display_path(), Some(path.as_path()));
        assert!(!app.dirty());
        assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, salt.structure);
    }
}

#[test]
fn partial_bonds_have_a_dashed_rail_on_insert_and_update() {
    use reshiki::bonds::BondPreset;

    for linked in [false, true] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab_index(app.tab.id).unwrap();
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        let c = s.add_atom("C", [0.; 3], None);
        s.add_atom("O", [1.28, 0., 0.], Some(c));
        if linked {
            let _ = app.studio3d_action(Action::SendTo2d);
            app.select_tab(tab);
        }
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.structure.bonds[0].order = 7;
        let json = StudioDocument::from_studio(studio)
            .to_json_pretty()
            .unwrap();
        studio.structure = StudioDocument::from_json(&json).unwrap().structure;
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(doc.bonds.len(), 1);
        assert_eq!(
            BondPreset::of(&doc.bonds[0]),
            Some(BondPreset::DashedDouble)
        );
        if !linked {
            let span = doc.atoms[0].position.distance(doc.atoms[1].position);
            let dash = reshiki::style::DEFAULT.world(reshiki::graphics::DASH_PT);
            assert!(span > doc.drawing_style.font_size() + 3. * dash);
        }

        // A style-only drawing edit must survive a linked geometry update.
        BondPreset::DoubleDashed.apply(&mut app.tab.doc.bonds[0]);
        app.select_tab(tab);
        app.tab.studio3d.as_mut().unwrap().structure.atoms[1].xyz[0] += 0.02;
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.bonds.len(), 1);
        assert_eq!(
            BondPreset::of(&app.tab.doc.bonds[0]),
            Some(BondPreset::DoubleDashed)
        );
    }
}

#[test]
fn special_drawing_bonds_survive_linked_updates_and_studio_files() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    for (left, right, order, native) in [
        ("C", "C", 4, 12),
        ("O", "H", 0, 0),
        ("Pt", "N", 5, 17),
        ("Re", "Re", 6, 4),
        ("C", "C", 7, 7),
    ] {
        let (mut app, _) = App::new();
        let doc = &mut app.tab.doc;
        let a = doc.add_atom(left, Point::new(0., 0.));
        let b = doc.add_atom(right, Point::new(36., 0.));
        doc.add_bond(b, a, order, "plain");
        let flat = Structure::from_document_2d(doc, &[a, b]).unwrap();
        doc.models.push(Model3d::new(
            doc,
            vec![
                Placed {
                    id: a,
                    xyz: [0.; 3],
                },
                Placed {
                    id: b,
                    xyz: [1.4, 0., 0.],
                },
            ],
            vec![],
            ForceField::Mmff94s,
        ));
        reshiki::models3d::require_version(doc);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.studio3d.as_ref().unwrap();
        let json = StudioDocument::from_studio(studio)
            .to_json_pretty()
            .unwrap();
        let saved = StudioDocument::from_json(&json).unwrap().structure;
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1);
        let bond = &app.tab.doc.bonds[0];
        assert_eq!(bond.order, order);
        let drawn: Vec<_> = flat
            .bonds
            .iter()
            .copied()
            .filter(|b| b.a < 2 && b.b < 2)
            .collect();
        assert_eq!(drawn, saved.bonds);
        if order == 0 {
            assert!(
                saved.bonds.is_empty(),
                "hydrogen interaction is drawing-only"
            );
            continue;
        }
        assert_eq!(saved.bonds[0].order, order);
        let request = super::super::compute::forcefield_request(&saved, &Default::default());
        assert_eq!(request.bonds[0].order, native);
        assert!(
            request
                .atoms
                .iter()
                .all(|atom| atom.aromatic == (order == 4))
        );
        if order == 5 {
            assert_eq!((bond.a, bond.b), (b, a));
            assert_eq!(saved.bonds[0].a, 1);
            assert_eq!(saved.bond_order_sum(1), 0);
            assert_eq!(saved.bond_order_sum(0), 1);
        }
    }
}

#[test]
fn aromatic_ring_takes_one_hydrogen_per_carbon_and_returns_as_aromatic() {
    use super::super::compute::{ComputeConfig, ComputeTask, run_native_forcefield};
    let mut doc = Document::default();
    let ids = reshiki::editing::ring(&mut doc, Point::new(0., 0.), 6, true, 36.);
    let mut ring = Structure::from_document_2d(&doc, &ids).unwrap();
    assert_eq!(ring.bond_order_sum(0), 4);
    assert_eq!(ring.formula_unicode(), "C₆H₆");
    assert_eq!(ring.add_hydrogens(), 0);
    assert!(ring.atoms.iter().all(|a| a.xyz[2].abs() < 1e-8));
    assert_eq!(ring.detect_point_group(0.05), "D6h");
    let all = (0..ring.atoms.len()).collect::<Vec<_>>();
    ring.rotate_atoms(&all, [1., 2., 3.], 37.);
    assert_eq!(ring.detect_point_group(0.05), "D6h");
    let result = run_native_forcefield(
        &ring,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    )
    .expect("MMFF94s on aromatic benzene");
    assert!(result.final_frame().unwrap().energy_ev.unwrap().is_finite());
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.tab.studio3d.as_mut().unwrap().structure = ring;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let reopened = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(reopened.bonds.len(), 6);
    assert!(reopened.bonds.iter().all(|b| b.order == 4));
    assert_eq!(reopened.models[0].hydrogens.len(), 6);
}

#[tokio::test]
async fn studio_transfer_reminders_fit_compact_new_and_linked_sends() {
    use crate::app::{Message, drawing_polish_qa::Ui};
    let size = iced::Size::new(1024., 640.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let output = std::env::var_os("RESHIKI_STUDIO_TRANSFER_QA").map(std::path::PathBuf::from);
    if let Some(dir) = &output {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (case, expected) in [
        ("ordinary", None),
        ("frozen", Some("Save a Studio file to keep atoms frozen.")),
        ("internal", Some("Save a Studio file to keep constraints.")),
        (
            "both",
            Some("Save a Studio file to keep frozen atoms and constraints."),
        ),
    ] {
        let (mut app, _) = App::new();
        app.recovered.clear();
        app.tab.busy = false;
        let _ = app.update(Message::WindowSize(size));
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let source = app.tab.id;
        let studio = app.tab.studio3d.as_mut().unwrap();
        match case {
            "frozen" => {
                studio.selection = vec![0];
                let _ = app.studio3d_action(Action::ToggleFreezeSelected);
            }
            "internal" | "both" => {
                if case == "both" {
                    studio.structure.atoms[2].frozen = true;
                }
                studio.selection = vec![0, 1];
                let _ = app.studio3d_action(Action::ToggleInternalFreeze);
            }
            _ => {}
        }
        for (id, action, prefix) in [
            ("studio3d-send-to-2d", "send", "Sent "),
            (
                "studio3d-update-2d-model",
                "update",
                "Updated linked 3D model",
            ),
        ] {
            let snapshot = ui.semantics(&app);
            let button = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
            assert_eq!(button.value.as_deref(), expected);
            assert!(button.enabled && button.bounds.is_within(&iced::Rectangle::with_size(size)));
            let visible = button.visible_bounds.unwrap();
            assert!(
                visible.width + 0.5 >= button.bounds.width
                    && visible.height + 0.5 >= button.bounds.height
            );
            if let Some(dir) = &output {
                ui.capture(&app, Some(&dir.join(format!("{case}-{action}.png"))));
            }
            ui.activate(&mut app, id);
            assert!(
                !app.error && app.status.starts_with(prefix),
                "{}",
                app.status
            );
            assert_eq!(app.tab.doc.models.len(), 1);
            if let Some(reminder) = expected {
                assert!(app.status.ends_with(reminder), "{}", app.status);
            } else {
                assert!(!app.status.contains("Save a Studio file"));
            }
            if let Some(dir) = &output {
                ui.capture(&app, Some(&dir.join(format!("{case}-{action}-status.png"))));
            }
            app.select_tab(app.tab_index(source).unwrap());
        }
    }
}

#[test]
fn sending_a_standalone_model_keeps_the_existing_drawing_visible() {
    let (mut app, _) = App::new();
    let center = app.tab.camera.center;
    let ids = reshiki::editing::ring(&mut app.tab.doc, center, 6, true, 36.);
    let original = reshiki::scene::selection_bounds(&app.tab.doc, &ids).unwrap();
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.tab.studio3d.as_mut().unwrap().structure = Structure::preset(Preset::Benzene);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let inserted = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    assert!(inserted.0.x > original.1.x);
    assert_eq!(
        reshiki::scene::selection_bounds(&app.tab.doc, &ids).unwrap(),
        original
    );
}

#[test]
fn dative_crossing_can_be_saved_in_studio_but_cannot_be_sent_as_a_drawing_crossing() {
    use super::super::structure::ImageBond;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    let s = &mut studio.structure;
    s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
    s.add_atom("Pt", [1., 0., 0.], None);
    s.add_atom("N", [9., 0., 0.], None);
    s.atoms[0].frozen = true;
    s.crossings = Some(vec![ImageBond {
        a: 1,
        b: 0,
        image: [1, 0, 0],
        order: 5,
    }]);
    let json = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    assert_eq!(
        StudioDocument::from_json(&json)
            .unwrap()
            .structure
            .crossings,
        studio.structure.crossings
    );
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, tab);
    assert!(app.error && app.status.contains("across cells"));
    assert!(!app.status.contains("Save a Studio file"));
}

#[test]
fn crossing_only_edits_keep_the_original_crystal_on_update() {
    for reopen in [false, true] {
        for order in [0, 2] {
            let (mut app, _) = App::new();
            let _ = app.studio3d_action(Action::OpenNewTab);
            let tab = app.tab.id;
            let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
            s.add_atom("C", [0.7, 0., 0.], None);
            s.add_atom("C", [9.3, 0., 0.], Some(0));
            s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
            let _ = app.studio3d_action(Action::SendTo2d);
            let original = app.tab.doc.models[0].clone();
            assert!(app.tab.doc.bonds.is_empty());
            assert_eq!(original.cell.as_ref().unwrap().crossing.len(), 1);
            if reopen {
                let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
            } else {
                app.select_tab(app.tab_index(tab).unwrap());
            }
            let studio = app.tab.studio3d.as_mut().unwrap();
            studio.selection = vec![0, 1];
            let _ = app.studio3d_action(if order == 0 {
                Action::RemoveSelectedBond
            } else {
                Action::SetSelectedBond(order)
            });
            let _ = app.studio3d_action(Action::SendTo2d);
            assert!(!app.error, "{}", app.status);
            let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
            assert_eq!(doc.models.len(), 2, "reopen={reopen} order={order}");
            assert_eq!(doc.models[0], original);
            let edited = &doc.models[1].cell.as_ref().unwrap().crossing;
            if order == 0 {
                assert!(edited.is_empty());
            } else {
                assert_eq!(edited[0].order, order);
            }
        }
    }
}

#[test]
fn fixed_contacts_preserve_direction_and_yield_to_direct_bonds() {
    use reshiki::attachments::{self, Kind};
    use reshiki::bonds::DATIVE;
    let mut doc = Document::default();
    let metal = doc.add_atom("Fe", Point::default());
    let left = doc.add_atom("C", Point::new(-20., 40.));
    let right = doc.add_atom("C", Point::new(20., 40.));
    let anchor = attachments::add(&mut doc, &[left, right], Kind::MultiCenter).unwrap();
    doc.add_bond(anchor, metal, DATIVE, "plain");
    doc.add_bond(metal, left, 1, "plain");
    let flat = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
    assert_eq!(flat.atoms.iter().filter(|a| a.source.is_some()).count(), 3);
    assert_eq!(flat.bonds.iter().filter(|b| b.a < 3 && b.b < 3).count(), 2);
    assert!(flat.bonds.iter().any(|b| b.connects(0, 1) && b.order == 1));
    assert!(
        flat.bonds
            .iter()
            .any(|b| (b.a, b.b, b.order) == (2, 0, DATIVE))
    );

    doc.atom_mut(anchor).unwrap().attachment = Some(Kind::Variable);
    let flat = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
    assert_eq!(flat.atoms.iter().filter(|a| a.source.is_some()).count(), 3);
    assert_eq!(flat.bonds.iter().filter(|b| b.a < 3 && b.b < 3).count(), 1);
    assert!(flat.bonds[0].connects(0, 1));
}

#[test]
fn linked_ferrocene_keeps_centroids_and_sends_edited_contacts_separately() {
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let fe = doc.add_atom("Fe", Point::default());
    for _ in 0..2 {
        *doc = reshiki::hotkeys::atom_edit(doc, fe, "j", 42.)
            .unwrap()
            .unwrap()
            .0;
    }
    let model = reshiki::geometry::coordination_start(doc, &[fe])
        .unwrap()
        .unwrap();
    doc.models.push(model);
    reshiki::models3d::require_version(doc);
    let drawing = doc.clone();
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    assert_eq!(s.atoms.len(), 21);
    let metal = s.atoms.iter().position(|a| a.source == Some(fe)).unwrap();
    let contacts: Vec<_> = s
        .bonds
        .iter()
        .filter(|b| b.a == metal || b.b == metal)
        .copied()
        .collect();
    assert_eq!(contacts.len(), 10);
    let flat = Structure::from_document_2d(&drawing, &drawing.all_ids()).unwrap();
    assert_eq!(flat.atoms.len(), 21);
    assert_eq!(flat.bonds.len(), 30);

    s.atoms[metal].xyz[0] += 0.1;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.atoms, drawing.atoms);
    assert_eq!(doc.bonds, drawing.bonds);
    assert_ne!(
        doc.models[0].frame_positions(),
        drawing.models[0].frame_positions()
    );
    assert!(!doc.models[0].is_stale(doc));
    let original = doc.models[0].clone();

    app.select_tab(app.tab_index(tab).unwrap());
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    assert!(s.remove_bond(contacts[0].a, contacts[0].b));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.models.len(), 2);
    assert_eq!(doc.models[0], original);
    assert!(doc.bonds.starts_with(&drawing.bonds));
    let copy = Structure::from_document_model(&doc, 1).unwrap();
    assert_eq!(copy.bonds.len(), 29);

    // Subsequent coordinate edits should update the new link.
    app.select_tab(app.tab_index(tab).unwrap());
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.atoms[metal].xyz[0] += 0.1;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 2, "{}", app.status);
    assert_eq!(app.tab.doc.models[0], original);
    assert_ne!(
        app.tab.doc.models[1].frame_positions(),
        doc.models[1].frame_positions()
    );
}

#[test]
fn ferrocene_rings_remain_separate_in_the_drawing_and_keep_the_3d_frame() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ferrocene));
    let studio = app.tab.studio3d.as_mut().unwrap();
    let xyz: Vec<_> = studio
        .structure
        .atoms
        .iter()
        .filter(|atom| atom.element != "H")
        .map(|atom| atom.xyz.map(|v| v as f32))
        .collect();
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.atoms.len(), 11);
    assert_eq!(
        doc.models[0]
            .atoms
            .iter()
            .map(|a| a.xyz)
            .collect::<Vec<_>>(),
        xyz
    );
    for (i, a) in doc.atoms.iter().enumerate() {
        for b in doc.atoms.iter().skip(i + 1) {
            assert!(
                a.position.distance(b.position) > doc.drawing_style.font_size(),
                "overlap {} and {}",
                a.id,
                b.id
            );
        }
    }
}

#[test]
fn flat_edit_in_3d_targets_the_whole_clicked_molecule_and_reuses_its_atoms() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &mut app.tab.doc;
    let unrelated = doc.models[0].clone();
    let c = doc.add_atom("C", Point::new(310., 20.));
    let n = doc.add_atom("N", Point::new(340., 20.));
    doc.add_bond(c, n, 1, "plain");
    app.set_selection(vec![n]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    assert_eq!(
        s.atoms.iter().filter_map(|a| a.source).collect::<Vec<_>>(),
        [c, n]
    );
    s.attach_fragment(Some(2), super::super::structure::FragmentKind::Methyl);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 2, "{}", app.status);
    assert_eq!(doc.models[0], unrelated);
    assert!(doc.models[1].contains(c) && doc.models[1].contains(n));
    assert_eq!(doc.atom(c).unwrap().position, Point::new(310., 20.));
    assert_eq!(doc.atoms.len(), 6);
    let added = doc.atoms.last().unwrap();
    assert!(doc.bond_between(c, added.id).is_some());
    let length = added.position.distance(doc.atom(c).unwrap().position);
    assert!((length - doc.drawing_style.bond_length_world).abs() < 0.001);
    assert_eq!(doc.models[1].display, reshiki::models3d::Display::Both);
}

fn copy_linked_octane() -> (App, Document) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.viewport = iced::Size::new(860., 580.);
    app.tab.camera.zoom = 1.;
    app.tab.camera.center = Point::new(128., 10.);
    let doc = &mut app.tab.doc;
    let length = doc.drawing_style.bond_length_world;
    let ids: Vec<_> = (0..8)
        .map(|i| {
            doc.add_atom(
                "C",
                Point::new(i as f32 * length * 0.8660254, (i % 2) as f32 * length * 0.5),
            )
        })
        .collect();
    for pair in ids.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let before = doc.clone();
    app.set_selection(vec![ids[0]]);
    for action in [
        Action::OpenLinkedFromSelection,
        Action::ClearSelection,
        Action::CopyCluster,
    ] {
        let _ = app.studio3d_action(action);
        assert!(!app.error, "{}", app.status);
    }
    (app, before)
}

#[test]
fn linked_paste_keeps_two_octanes_apart_and_undo_restores_the_original_chain() {
    use crate::app::Message;
    let (mut app, before) = copy_linked_octane();
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::PasteCluster);
    let pose = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .structure
        .atoms
        .iter()
        .filter(|a| a.element == "C")
        .map(|a| a.xyz.map(|v| v as f32))
        .collect::<Vec<_>>();
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 1, "{}", app.status);
    assert_eq!(doc.atoms.len(), 16);
    assert_eq!(doc.bonds.len(), 14);
    for atom in &before.atoms {
        assert_eq!(doc.atom(atom.id).unwrap().position, atom.position);
    }
    let gap = doc.atoms[8].position.x - doc.atoms[7].position.x;
    assert!(
        gap >= doc.drawing_style.bond_length_world - 0.001,
        "gap {gap}"
    );
    assert_eq!(
        doc.models[0]
            .atoms
            .iter()
            .map(|a| a.xyz)
            .collect::<Vec<_>>(),
        pose
    );
    let updated = doc.clone();
    let (lo, hi) = reshiki::scene::selection_bounds(doc, &doc.models[0].linked_atoms).unwrap();
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    for point in [lo, hi] {
        assert!(
            iced::Rectangle::with_size(paper.size()).contains(app.tab.camera.screen(point, paper)),
            "{point:?} outside drawing"
        );
    }
    assert_eq!(app.tab.camera.zoom, 1.);
    assert_eq!(app.tab.selected, [before.atoms[0].id]);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, updated);
    app.select_tab(app.tab_index(studio).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.atoms, updated.atoms);
    assert_eq!(app.tab.doc.models.len(), 1);
}

#[test]
fn linked_paste_uses_free_space_in_a_figure_frame_and_clears_its_border_if_full() {
    use reshiki::graphics::{Graphic, GraphicKind};
    for edge in [900., 220.] {
        let (mut app, [a, ..]) = linked_chain();
        let doc = &mut app.tab.doc;
        for (left, right) in [(-100., edge), (155., 190.)] {
            doc.graphics.push(Graphic::dragged(
                doc.next_id(),
                GraphicKind::Rectangle,
                Point::new(left, -120.),
                Point::new(right, 120.),
                Default::default(),
                Default::default(),
                false,
            ));
        }
        let before = doc.clone();
        app.set_selection(vec![a]);
        for action in [
            Action::OpenLinkedFromSelection,
            Action::ClearSelection,
            Action::CopyCluster,
            Action::PasteCluster,
            Action::SendTo2d,
        ] {
            let _ = app.studio3d_action(action);
            assert!(!app.error, "{}", app.status);
        }
        let doc = &app.tab.doc;
        assert_eq!(doc.atoms.len(), 8);
        assert_eq!(doc.graphics, before.graphics);
        let ids = reshiki::molecule_names::component(doc, doc.atoms[4].id);
        let (left, right) = reshiki::scene::selections_ink_bounds(doc, &[ids])[0].unwrap();
        let gap = doc.drawing_style.bond_length_world - 0.001;
        assert!(left.x >= doc.graphics[1].bounds().1.x + gap, "{left:?}");
        if edge == 900. {
            assert!(right.x + gap <= edge, "{right:?} outside the frame");
        } else {
            assert!(left.x >= doc.graphics[0].bounds().1.x + gap, "{left:?}");
        }
        let _ = app.update(crate::app::Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
}

#[test]
fn linked_paste_keeps_the_reaction_side_of_the_edited_molecule() {
    use crate::app::Message;
    use reshiki::{
        arrows::{ArrowStyle, Preset as ArrowPreset},
        document::Arrow,
        reactions,
    };
    for (reverse, intermediate) in [(false, false), (true, false), (false, true)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let a = doc.add_atom("C", Point::new(0., 0.));
        let b = doc.add_atom("C", Point::new(42., 0.));
        doc.add_bond(a, b, 2, "plain");
        let [c, d, e, f] = [(294., -21.), (336., -21.), (336., 21.), (294., 21.)]
            .map(|(x, y)| doc.add_atom("C", Point::new(x, y)));
        for (first, last) in [(c, d), (d, e), (e, f), (f, c)] {
            doc.add_bond(first, last, 1, "plain");
        }
        let add_arrow = |doc: &mut Document, start: f32, end: f32| {
            let id = doc.next_id();
            doc.arrows.push(Arrow::new(
                id,
                Point::new(start, 0.),
                Point::new(end, 0.),
                ArrowPreset::Forward,
                ArrowStyle::preset(ArrowPreset::Forward),
            ));
            id
        };
        let arrow = if reverse {
            add_arrow(doc, 231., 105.)
        } else {
            add_arrow(doc, 105., 231.)
        };
        let previous = intermediate.then(|| {
            let first = doc.add_atom("C", Point::new(-294., 0.));
            let second = doc.add_atom("C", Point::new(-252., 0.));
            doc.add_bond(first, second, 1, "plain");
            add_arrow(doc, -189., -63.)
        });
        let before = doc.clone();
        let rx = reactions::preview(doc, arrow).unwrap();
        assert_eq!((rx.reactants.len(), rx.products.len()), (1, 1));
        app.set_selection(vec![a]);
        for action in [
            Action::OpenLinkedFromSelection,
            Action::ClearSelection,
            Action::CopyCluster,
            Action::PasteCluster,
            Action::SendTo2d,
        ] {
            let _ = app.studio3d_action(action);
            assert!(!app.error, "{}", app.status);
        }
        let doc = &app.tab.doc;
        let rx = reactions::preview(doc, arrow).unwrap();
        assert_eq!(doc.atoms.len(), before.atoms.len() + 2);
        let expected = if reverse { (1, 2) } else { (2, 1) };
        assert_eq!((rx.reactants.len(), rx.products.len()), expected);
        if let Some(previous) = previous {
            let step = reactions::preview(doc, previous).unwrap();
            assert_eq!((step.reactants.len(), step.products.len()), (1, 2));
            assert!(
                doc.atoms
                    .iter()
                    .skip(before.atoms.len())
                    .all(|a| a.position.y >= doc.drawing_style.bond_length_world)
            );
        }
        assert_eq!(doc.arrows, before.arrows);
        for atom in &before.atoms {
            assert_eq!(doc.atom(atom.id).unwrap().position, atom.position);
        }
        let updated = doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, updated);
    }
}

#[test]
fn cross_tab_paste_clears_labels_and_the_original_drawing_after_flattening() {
    use reshiki::models3d::{self, Drawn, Layout};
    let (mut app, _) = copy_linked_octane();
    app.add_tab();
    let doc = &mut app.tab.doc;
    let c = doc.add_atom("C", Point::new(-120., 0.));
    let o = doc.add_atom("O", Point::new(120., 0.));
    doc.add_bond(c, o, 1, "plain");
    app.set_selection(vec![c]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &mut app.tab.doc;
    let saved = Drawn::of(doc, &doc.models[0]);
    doc.atom_mut(c).unwrap().position.x = -21.;
    doc.atom_mut(o).unwrap().position.x = 21.;
    doc.models[0].drawn = Some(saved.kept(doc, &doc.models[0]));
    doc.models[0].layout = Layout::View;
    let mut panel = reshiki::graphics::Graphic::dragged(
        doc.next_id(),
        reshiki::graphics::GraphicKind::RoundedRectangle,
        Point::new(-200., -220.),
        Point::new(800., 220.),
        Default::default(),
        Default::default(),
        false,
    );
    panel.panel = Some(Default::default());
    doc.graphics.push(panel);
    app.set_selection(vec![o]);
    for action in [
        Action::OpenLinkedFromSelection,
        Action::PasteCluster,
        Action::SendTo2d,
    ] {
        let _ = app.studio3d_action(action);
        assert!(!app.error, "{}", app.status);
    }
    let doc = &mut app.tab.doc;
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.atoms.len(), 10);
    for right in [21., 120.] {
        if right == 120. {
            assert!(models3d::restore_drawing(doc, 0));
        }
        assert_eq!(doc.atom(o).unwrap().position.x, right);
        let (_, hi) = reshiki::scene::atom_label_bounds(doc.atom(o).unwrap(), doc).unwrap();
        let gap = doc.drawing_style.bond_length_world - 0.001;
        for atom in &doc.atoms[2..] {
            assert!(atom.position.x >= hi.x + gap);
            assert!(doc.graphics[0].frame_contains(atom.position));
        }
    }
}

#[test]
fn a_separate_group_clears_the_chain_without_moving_a_bonded_branch() {
    use super::super::structure::FragmentKind;
    let (mut app, [a, _, _, _]) = linked_chain();
    app.set_selection(vec![a]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.active_fragment = FragmentKind::Hydroxyl;
    let hydrogen = studio.structure.adjacency()[0]
        .iter()
        .copied()
        .find(|&i| studio.structure.atoms[i].element == "H")
        .unwrap();
    studio.place_fragment(Some(hydrogen), [0.; 3]);
    studio.active_fragment = FragmentKind::Phenyl;
    studio.place_fragment(None, [5., 0., 0.]);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 1, "{}", app.status);
    let length = doc.drawing_style.bond_length_world;
    let branch = &doc.atoms[4];
    assert!(doc.bond_between(a, branch.id).is_some());
    assert!((branch.position.distance(doc.atom(a).unwrap().position) - length).abs() < 0.001);
    let chain = reshiki::molecule_names::component(doc, a);
    let ring = reshiki::molecule_names::component(doc, doc.atoms[5].id);
    assert_eq!((chain.len(), ring.len()), (5, 6));
    let bounds = reshiki::scene::selections_ink_bounds(doc, &[chain, ring]);
    let [Some((_, right)), Some((left, _))] = bounds.as_slice() else {
        panic!("missing ink");
    };
    assert!(left.x - right.x >= length - 0.001);
}

#[test]
fn linked_fragment_add_and_delete_update_one_model_with_one_undo_each() {
    use reshiki::models3d::{self, Display};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab_index(app.tab.id).unwrap();
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.add_atom("C", [0.; 3], None);
    let _ = app.studio3d_action(Action::SendTo2d);
    models3d::set_display(&mut app.tab.doc, 0, Display::ThreeD);
    let c = app.tab.doc.atoms[0].id;
    let center = models3d::frame_origin(&app.tab.doc, &app.tab.doc.models[0]);
    app.select_tab(tab);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.attach_fragment(Some(0), super::super::structure::FragmentKind::Hydroxyl);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    let with_oh = app.tab.doc.clone();
    assert_eq!(with_oh.models[0].display, Display::ThreeD);
    assert_eq!(models3d::frame_origin(&with_oh, &with_oh.models[0]), center);
    let o = with_oh.atoms.iter().find(|a| a.element == "O").unwrap().id;
    assert!(with_oh.bond_between(c, o).is_some());
    assert_eq!(with_oh.models[0].hydrogens.len(), 1);
    app.set_selection(vec![o]);
    app.select_tab(tab);
    app.tab
        .studio3d
        .as_mut()
        .unwrap()
        .structure
        .delete_atoms(&[1, 2]);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].frame_sources(), [Some(c)]);
    assert!(app.tab.doc.atom(o).is_none());
    assert_eq!(app.tab.selected, [c]);
    let _ = app.update(crate::app::Message::Undo);
    assert_eq!(app.tab.doc.models, with_oh.models);
    assert!(app.tab.doc.bond_between(c, o).is_some());
}

#[test]
fn linked_group_keeps_its_new_drawing_id_through_studio_undo_and_redo() {
    use super::super::structure::FragmentKind;
    for send_after_undo in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let c = app.tab.doc.add_atom("C", Point::default());
        app.set_selection(vec![c]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let tab = app.tab.id;
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.active_fragment = FragmentKind::Hydroxyl;
        studio.place_fragment(Some(1), [0.; 3]);
        let o = studio.selection[0];
        let initial = studio.structure.atoms[o].xyz;
        let _ = app.studio3d_action(Action::NudgeSelected([0., 0., 0.5]));
        let moved = app.tab.studio3d.as_ref().unwrap().structure.atoms[o].xyz;
        assert_ne!(initial, moved);
        if send_after_undo {
            let _ = app.studio3d_action(Action::Undo);
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        let ids = app.tab.doc.models[0].frame_sources();
        let oxygen = ids[1].unwrap();
        assert!(app.tab.doc.bond_between(c, oxygen).is_some());

        app.select_tab(app.tab_index(tab).unwrap());
        let (action, expected) = if send_after_undo {
            (Action::Redo, moved)
        } else {
            (Action::Undo, initial)
        };
        let _ = app.studio3d_action(action);
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        assert_eq!(doc.models[0].frame_sources(), ids);
        assert_eq!(
            doc.models[0].frame_positions()[1],
            expected.map(|x| x as f32)
        );
        assert_eq!(doc.atoms.len(), 2);
    }
}

// Generated geometry uses local parent IDs. Resolve each to the drawing
// atom before checking the methyls and the unprotonated coordination sites.
fn assert_only_methyl_hydrogens(doc: &Document) {
    let model = &doc.models[0];
    let sources = model.geometry_sources();
    for (atom, source) in model.atoms.iter().zip(sources) {
        let drawn = doc.atom(source.unwrap()).unwrap();
        let count = model
            .hydrogens
            .iter()
            .filter(|h| h.parent == atom.id)
            .count();
        let expected = if drawn.element == "C" { 3 } else { 0 };
        assert_eq!(
            count, expected,
            "wrong H count on {} #{}",
            drawn.element, drawn.id
        );
    }
}

#[test]
fn linked_phosphine_preserves_dative_paint_charge_and_typed_hydrogens_on_rebuild() {
    use reshiki::bonds::DATIVE;

    for display in ["solid", "plain", "dashed"] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let lu = doc.add_atom("Lu", Point::new(-40., 0.));
        let p = doc.add_atom("P", Point::default());
        doc.atom_mut(lu).unwrap().charge = 3;
        doc.add_bond(p, lu, DATIVE, display);
        let methyls = [(30., 0.), (0., 30.), (0., -30.)].map(|(x, y)| {
            let c = doc.add_atom("C", Point::new(x, y));
            doc.add_bond(p, c, 1, "plain");
            let atom = doc.atom_mut(c).unwrap();
            atom.no_implicit = true;
            atom.explicit_h = 3;
            atom.label_h = 3;
            c
        });
        app.set_selection(vec![p]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let tab = app.tab.studio3d.as_mut().unwrap();
        tab.selection = vec![0, 1];
        let (_, bond) = tab.selected_dative_bond().unwrap();
        assert_eq!((bond.a, bond.b, bond.order), (1, 0, DATIVE));
        assert_eq!(tab.structure.atoms.len(), 14);
        assert_eq!(tab.structure.add_hydrogens(), 0);
        let _ = app.studio3d_action(Action::NudgeSelected([0., 0., 0.1]));
        // A flat source has no frame yet, so this send must rebuild it.
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1);
        let b = doc.bond_between(lu, p).unwrap().1;
        assert_eq!(
            (b.a, b.b, b.order, b.display.as_str()),
            (p, lu, DATIVE, display)
        );
        assert!(!b.projection);
        assert_eq!(doc.atom(lu).unwrap().charge, 3);
        assert_eq!(doc.models[0].hydrogens.len(), 9);
        assert_only_methyl_hydrogens(doc);
        for id in methyls {
            let c = doc.atom(id).unwrap();
            assert_eq!((c.explicit_h, c.label_h, c.no_implicit), (3, 3, true));
        }
        let reopened = Structure::from_document_model(doc, 0).unwrap();
        assert_eq!(reopened.bond_order_sum(1), 3);
        assert_eq!(reopened.total_charge(), 3);
        doc.validate().unwrap();
    }
}

fn single_bonded_phosphine() -> (Document, u64, u64) {
    let mut doc = Document::default();
    let lu = doc.add_atom("Lu", Point::default());
    let p = doc.add_atom("P", Point::new(40., 0.));
    doc.add_bond(lu, p, 1, "plain");
    for (x, y) in [(30., 0.), (0., 30.), (0., -30.)] {
        let c = doc.add_atom("C", Point::new(40. + x, y));
        doc.add_bond(p, c, 1, "plain");
        let o = doc.add_atom("O", Point::new(-x, y));
        let methyl = doc.add_atom("C", Point::new(-2. * x, 2. * y));
        doc.add_bond(lu, o, 1, "plain");
        doc.add_bond(o, methyl, 1, "plain");
    }
    (doc, lu, p)
}

#[test]
fn linked_dative_trims_inferred_phosphine_h_across_send_undo_redo_and_reopen() {
    use reshiki::bonds::DATIVE;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (mut drawing, lu, p) = single_bonded_phosphine();
    // A drawn single bond refreshes the visible PH before the Studio lift.
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut drawing);
    let phosphorus = drawing.atom(p).unwrap();
    assert_eq!((phosphorus.label_h, phosphorus.explicit_h), (1, 0));
    let ids = drawing.all_ids();
    app.tab.doc = drawing;
    app.set_selection(vec![p]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.selection = vec![0, 1];
    assert_eq!(studio.structure.atoms.len(), 11 + 19);
    assert_eq!(studio.structure.bond_order_sum(1), 5);

    for (action, order, count) in [
        (Action::SetSelectedBond(DATIVE), DATIVE, 18),
        (Action::Undo, 1, 19),
        (Action::Redo, DATIVE, 18),
    ] {
        let _ = app.studio3d_action(action);
        let studio = app.tab.studio3d.as_mut().unwrap();
        assert_eq!(studio.selection, [0, 1]);
        let s = &mut studio.structure;
        assert_eq!(s.name, s.formula_unicode());
        assert_eq!(s.atoms.len(), 11 + count);
        assert_eq!(s.bond_order_sum(1), if order == DATIVE { 3 } else { 5 });
        assert_eq!(
            s.recommended_multiplicity(),
            if order == DATIVE { 1 } else { 2 }
        );
        assert_eq!(s.add_hydrogens(), 0);

        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(doc.all_ids(), ids);
        assert_eq!(doc.models.len(), 1);
        assert_eq!(doc.models[0].hydrogens.len(), count);
        let bond = doc.bond_between(lu, p).unwrap().1;
        assert_eq!(bond.order, order);
        assert_eq!(doc.atom(p).unwrap().label_h, u32::from(order == 1));
        if order == DATIVE {
            assert_eq!((bond.a, bond.b, bond.display.as_str()), (p, lu, "solid"));
            assert_only_methyl_hydrogens(&doc);
            let reopened = Structure::from_document_model(&doc, 0).unwrap();
            assert_eq!(reopened.bond_order_sum(1), 3);
        }
        app.select_tab(app.tab_index(tab).unwrap());
    }

    // Unchecking is a bond edit. Only Undo should restore the original P–H.
    for order in [1, DATIVE, DATIVE] {
        let _ = app.studio3d_action(Action::SetSelectedBond(order));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.selected_dative_bond().unwrap().1.order, order);
        assert_eq!(studio.structure.atoms.len(), 11 + 18);
        let _ = app.studio3d_action(Action::SendTo2d);
        if order == 1 {
            assert!(app.prompt.is_some());
            let _ = app.update(crate::app::Message::Prompt(
                crate::app::prompt::Answer::DontSave,
            ));
        }
        assert!(!app.error, "{}", app.status);
        let doc = &app.tab.doc;
        assert_eq!(doc.all_ids(), ids);
        assert_eq!(doc.bond_between(lu, p).unwrap().1.order, order);
        assert_eq!(doc.atom(p).unwrap().label_h, u32::from(order == 1));
        assert_eq!(doc.models[0].hydrogens.len(), 18);
        app.select_tab(app.tab_index(tab).unwrap());
    }
}

#[test]
fn dative_keeps_explicit_imported_and_protected_phosphine_h() {
    use super::super::{Studio, handle_studio_local_action, structure::InternalConstraint};
    use reshiki::bonds::DATIVE;
    use reshiki::models3d::{ForceField, Hydrogen, Model3d, Placed};

    let (mut doc, _, p) = single_bonded_phosphine();
    let lift = |doc: &Document| Structure::from_document_2d(doc, &doc.all_ids()).unwrap();
    let check = |s: Structure| {
        let mut studio = Studio::new(None, s.clone(), None, None, [1; 3]);
        studio.selection = vec![1, 0];
        handle_studio_local_action(&mut studio, Action::SetSelectedBond(DATIVE));
        assert_eq!(studio.selected_dative_bond().unwrap().1.order, DATIVE);
        assert_eq!(studio.structure.atoms, s.atoms);
        assert_eq!(studio.structure.constraints, s.constraints);
    };
    let flat = lift(&doc);
    let h = flat.atoms.iter().position(|a| a.element == "H").unwrap();
    assert!(flat.bonds.iter().any(|b| b.connects(1, h)));
    let studio = Studio::new(None, flat.clone(), None, None, [1; 3]);
    let json = StudioDocument::from_studio(&studio)
        .to_json_pretty()
        .unwrap();
    check(StudioDocument::from_json(&json).unwrap().structure);
    // XYZ imports can fold a real H into a model slot with no drawing ID.
    let placed = flat
        .atoms
        .iter()
        .filter_map(|a| {
            Some(Placed {
                id: a.source?,
                xyz: a.xyz.map(|v| v as f32),
            })
        })
        .collect();
    let hydrogens = vec![Hydrogen {
        parent: p,
        xyz: flat.atoms[h].xyz.map(|v| v as f32),
    }];
    let mut model = Model3d::unfitted(placed, hydrogens, ForceField::Mmff94s);
    model.file_geometry = true;
    let mut imported = doc.clone();
    imported.models.push(model);
    check(Structure::from_document_model(&imported, 0).unwrap());
    let mut manual = flat.clone();
    manual.delete_atoms(&[h]);
    manual.add_atom("H", flat.atoms[h].xyz, Some(1));
    check(manual);
    let mut constrained = flat.clone();
    constrained.constraints.push(InternalConstraint {
        atoms: vec![1, h],
        scan: None,
    });
    check(constrained);
    let mut frozen = flat.clone();
    frozen.atoms[h].frozen = true;
    check(frozen);
    let mut heavy = flat.clone();
    heavy.atoms[h].isotope = Some(2);
    check(heavy);
    let mut charged = flat.clone();
    charged.atoms[1].charge = 1;
    check(charged);
    let mut unsaturated = flat;
    unsaturated.remove_bond(1, 2);
    check(unsaturated);

    let mut typed = doc.clone();
    let atom = typed.atom_mut(p).unwrap();
    atom.no_implicit = true;
    atom.explicit_h = 1;
    atom.label_h = 1;
    check(lift(&typed));
    let drawn = doc.add_atom("H", Point::new(60., 20.));
    doc.add_bond(p, drawn, 1, "plain");
    check(lift(&doc));
}

#[test]
fn dative_remaps_later_selection_and_constraints_with_the_trim() {
    use super::super::{Studio, handle_studio_local_action, structure::InternalConstraint};
    use reshiki::bonds::DATIVE;

    let (doc, _, _) = single_bonded_phosphine();
    let mut s = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
    s.remove_bond(0, 1);
    let lu = s.add_atom("Lu", [4., 0., 0.], Some(1));
    s.constraints.push(InternalConstraint {
        atoms: vec![1, lu],
        scan: None,
    });
    let mut studio = Studio::new(None, s, None, None, [1; 3]);
    studio.selection = vec![lu, 1];
    handle_studio_local_action(&mut studio, Action::SetSelectedBond(DATIVE));
    assert_eq!(studio.selection, [lu - 1, 1]);
    assert_eq!(studio.structure.constraints[0].atoms, [1, lu - 1]);
    let (_, bond) = studio.selected_dative_bond().unwrap();
    assert_eq!((bond.a, bond.b, bond.order), (1, lu - 1, DATIVE));
}

#[test]
fn linked_projected_dative_is_not_a_checkbox_target() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let lu = doc.add_atom("Lu", Point::default());
    let n = doc.add_atom("N", Point::new(32., 0.));
    doc.add_bond(n, lu, reshiki::bonds::DATIVE, "wedge");
    doc.bonds[0].projection = true;
    app.set_selection(vec![n]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.studio3d.as_mut().unwrap();
    tab.selection = vec![0, 1];
    assert!(tab.selected_dative_bond().is_none());
}

fn assert_two_coordinated_phosphines(drawing: &Document) {
    let mut doc = Document::from_native_file(&drawing.file_json().unwrap()).unwrap();
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut doc);
    assert_eq!(doc.atoms.len(), 9);
    assert_eq!(doc.models[0].hydrogens.len(), 18);
    assert_only_methyl_hydrogens(&doc);
    let ru = doc.atoms.iter().find(|a| a.element == "Ru").unwrap();
    for p in doc.atoms.iter().filter(|a| a.element == "P") {
        let bond = doc.bond_between(ru.id, p.id).unwrap().1;
        assert_eq!(
            (bond.a, bond.b, bond.order, bond.display.as_str()),
            (p.id, ru.id, reshiki::bonds::DATIVE, "solid")
        );
        assert_eq!((p.label_h, p.explicit_h), (0, 0));
    }
    let state = reshiki::chemistry::document::prepare(&doc).unwrap().state;
    let properties = reshiki::chemistry::properties(&state.graph.atom_facts().unwrap()).unwrap();
    assert_eq!(properties.formula, "C6H18P2Ru");
    assert_eq!(properties.unpaired_electrons, 0);
    let lifted = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
    assert_eq!(lifted.atoms.len(), 27);
    doc.validate().unwrap();
}

#[test]
fn studio_atom_numbers_survive_folded_hydrogens_reload_and_linked_edits() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let mut input = super::super::tolman::tests::twisted_methyls(60.);
    let second = input.attach_fragment(Some(0), super::FragmentKind::PMe3);
    assert_eq!(second, 14);
    // A file's bond list need not follow its atom order.
    input.bonds.reverse();
    app.tab.studio3d.as_mut().unwrap().structure = input.clone();
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let saved = app.tab.doc.file_json().unwrap();

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::from_native_file(&saved).unwrap();
    let model = &app.tab.doc.models[0];
    let frames = model.frame_positions();
    let sources = model.frame_sources();
    assert_eq!(sources.iter().position(Option::is_none), Some(9));
    let donor = app
        .tab
        .doc
        .atoms
        .iter()
        .rfind(|a| a.element == "P")
        .unwrap()
        .id;
    app.set_selection(vec![donor]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.selection, [second]);
    let coordinates = |s: &Structure| {
        s.atoms
            .iter()
            .map(|a| a.xyz.map(|v| v as f32))
            .collect::<Vec<_>>()
    };
    assert_eq!(coordinates(&studio.structure), coordinates(&input));
    assert_eq!(studio.structure.atoms[second].source, Some(donor));
    for bond in &input.bonds {
        assert!(studio.structure.bonds.contains(bond), "{bond:?}");
    }

    // Update one folded H and one heavy atom. Calculation frame numbers must not change.
    let first_h = 3;
    app.tab.studio3d.as_mut().unwrap().selection = vec![first_h, second];
    let _ = app.studio3d_action(Action::NudgeSelected([0., 0., 0.15]));
    let edited = coordinates(&app.tab.studio3d.as_ref().unwrap().structure);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models.len(), 1);
    let again = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let model = &again.models[0];
    assert_eq!(model.frame_sources(), sources);
    let mut expected = frames.clone();
    for i in [first_h, second] {
        let slot = frames
            .iter()
            .position(|p| *p == input.atoms[i].xyz.map(|v| v as f32))
            .unwrap();
        assert_ne!(edited[i], frames[slot]);
        expected[slot] = edited[i];
    }
    assert_eq!(model.frame_positions(), expected);
    assert_eq!(
        coordinates(&Structure::from_document_model(&again, 0).unwrap()),
        expected
    );
    assert_eq!(
        coordinates(&Structure::from_linked_model(&again, model).unwrap()),
        edited
    );
}

#[test]
fn coordinated_phosphines_keep_the_studio_h_count_in_the_drawing() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let ru = s.add_atom("Ru", [0.; 3], None);
    for _ in 0..2 {
        let p = s.attach_fragment(Some(ru), super::FragmentKind::PMe3);
        assert_eq!(s.bond_order_sum(p), 3);
    }
    s.add_hydrogens();
    assert_eq!(s.atoms.len(), 27);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.prompt.is_none());
    assert!(!app.error, "{}", app.status);
    assert_two_coordinated_phosphines(&app.tab.doc);
}

#[tokio::test]
async fn imported_phosphines_offer_one_undoable_coordination_edit_before_sending() {
    use crate::app::{Message, drawing_polish_qa::Ui};
    let size = iced::Size::new(1024., 640.);
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    let mut s = super::super::tolman::tests::twisted_methyls(60.);
    let second = s.attach_fragment(Some(0), super::FragmentKind::PMe3);
    s.set_bond_order(0, 1, 1);
    s.set_bond_order(0, second, 1);
    let initial = s.bonds.clone();
    let xyz = s.atoms.iter().map(|a| a.xyz).collect::<Vec<_>>();
    studio.structure = s;
    studio.page = super::super::InspectorPage::Analyze;
    studio.selection = vec![1];
    let _ = app.studio3d_action(Action::SetTolmanMode(super::super::TolmanMode::Minimum));
    let _ = app.studio3d_action(Action::ClearSelection);
    let assert_preview = |app: &App| {
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.selection.is_empty());
        assert_eq!(studio.visible_tolman().unwrap().donor, 1);
        assert!(studio.minimum_pose().is_some());
        assert!(
            studio
                .structure
                .atoms
                .iter()
                .map(|a| a.xyz)
                .eq(xyz.iter().copied())
        );
    };
    assert_preview(&app);
    ui.activate(&mut app, "studio3d-send-to-2d");
    let snapshot = ui.semantics(&app);
    for id in ["prompt-cancel", "prompt-keep-single", "prompt-use-dative"] {
        let button = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
        assert!(button.enabled && button.bounds.is_within(&iced::Rectangle::with_size(size)));
    }
    ui.activate(&mut app, "prompt-cancel");
    assert_eq!(app.tab.id, tab);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.structure.bonds, initial);
    assert!(studio.undo_stack.is_empty());
    ui.activate(&mut app, "studio3d-send-to-2d");
    ui.activate(&mut app, "prompt-use-dative");
    assert!(!app.error, "{}", app.status);
    assert_two_coordinated_phosphines(&app.tab.doc);
    app.select_tab(app.tab_index(tab).unwrap());
    assert_preview(&app);
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure.bonds, initial);
    assert_preview(&app);
    let _ = app.studio3d_action(Action::Redo);
    assert_preview(&app);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.prompt.is_none());
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_two_coordinated_phosphines(&app.tab.doc);
}

#[test]
fn a_removed_inferred_p_h_is_not_silently_readded_on_the_linked_drawing() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (mut drawing, lu, p) = single_bonded_phosphine();
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut drawing);
    app.tab.doc = drawing;
    app.set_selection(vec![p]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let h = studio.structure.adjacency()[1]
        .iter()
        .copied()
        .find(|&i| studio.structure.atoms[i].element == "H")
        .unwrap();
    studio.selection = vec![h];
    let _ = app.studio3d_action(Action::DeleteSelected);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.prompt.is_some());
    let _ = app.update(crate::app::Message::Prompt(
        crate::app::prompt::Answer::Save,
    ));
    let doc = &app.tab.doc;
    assert_eq!(
        doc.bond_between(p, lu).unwrap().1.order,
        reshiki::bonds::DATIVE
    );
    assert_eq!(doc.atom(p).unwrap().label_h, 0);
    assert_only_methyl_hydrogens(doc);
}

#[test]
fn coordinated_phosphines_count_folded_h_but_keep_drawn_deuterium() {
    for isotope in [None, Some(2)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
        let ru = s.add_atom("Ru", [0.; 3], None);
        let p = s.add_atom("P", [2.2, 0., 0.], Some(ru));
        s.add_atom("C", [3., 1., 0.], Some(p));
        s.add_atom("C", [3., -1., 0.], Some(p));
        let h = s.add_atom("H", [2.5, 0., 1.], Some(p));
        s.atoms[h].isotope = isotope;
        s.add_hydrogens();
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(app.prompt.is_some());
        let _ = app.update(crate::app::Message::Prompt(
            crate::app::prompt::Answer::Save,
        ));
        assert!(!app.error, "{}", app.status);
        let doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        let p = doc.atoms.iter().find(|a| a.element == "P").unwrap();
        let folded = u32::from(isotope.is_none());
        assert_eq!((p.label_h, p.explicit_h), (folded, 0));
        assert_eq!(doc.models[0].hydrogens.len(), 6 + folded as usize);
        let s = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
        assert_eq!(s.atoms.len(), 11);
        assert_eq!(
            s.atoms.iter().filter_map(|a| a.isotope).collect::<Vec<_>>(),
            isotope.into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn studio_dative_checkbox_uses_the_preferred_style_and_leaves_the_alkoxo_single() {
    use reshiki::bonds::DATIVE;
    for (arrows, display) in [(false, "solid"), (true, "plain")] {
        let (mut app, _) = App::new();
        app.appearance.dative_arrows = arrows;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab.studio3d.as_mut().unwrap();
        let s = &mut tab.structure;
        let lu = s.add_atom("Lu", [0.; 3], None);
        let p = s
            .attach_fragment_at(None, [2.8, 0., 0.], super::FragmentKind::PMe3)
            .0;
        s.set_bond_order(lu, p, 1);
        let o = s.add_atom("O", [-2., 0., 0.], Some(lu));
        s.add_atom("C", [-3.2, 0.8, 0.], Some(o));
        tab.selection = vec![lu, p];
        let _ = app.studio3d_action(Action::SetSelectedBond(DATIVE));
        let _ = app.studio3d_action(Action::AddHydrogens);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert!(!app.error, "{}", app.status);
        let doc = &app.tab.doc;
        let id = |element| doc.atoms.iter().find(|a| a.element == element).unwrap().id;
        let (lu, p, o) = (id("Lu"), id("P"), id("O"));
        let contact = doc.bond_between(lu, p).unwrap().1;
        assert_eq!((contact.a, contact.b, contact.order), (p, lu, DATIVE));
        assert_eq!(contact.display, display);
        assert!(!contact.projection);
        assert_eq!(doc.bond_between(lu, o).unwrap().1.order, 1);
        assert_eq!(doc.models[0].hydrogens.len(), 12);
        assert_only_methyl_hydrogens(doc);
        doc.validate().unwrap();
    }
}

#[tokio::test]
#[ignore = "Opt-in real renderer check for the compact Studio inspector"]
async fn studio_dative_toggle_stays_under_the_pointer() {
    use crate::app::{Message, drawing_polish_qa::Ui};
    use iced::{Event, mouse};

    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::new(size, false).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.update(Message::WindowSize(size));
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.inspector_open = true;
    let tab = app.tab.studio3d.as_mut().unwrap();
    let s = &mut tab.structure;
    let lu = s.add_atom("Lu", [0.; 3], None);
    let p = s
        .attach_fragment_at(None, [2.8, 0., 0.], super::FragmentKind::PMe3)
        .0;
    s.set_bond_order(lu, p, 1);
    tab.selection = vec![lu, p];
    tab.sync_selection_inputs();
    let toggle = |ui: &mut Ui, app: &App| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|n| n.id == "studio3d-dative")
            .unwrap()
    };
    let at = toggle(&mut ui, &app).visible_bounds.unwrap().center();
    ui.move_pointer(&mut app, at);
    for checked in [true, false] {
        for e in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            ui.event(
                &mut app,
                Event::Mouse(e),
                &mut iced::advanced::clipboard::Null,
            );
        }
        let n = toggle(&mut ui, &app);
        assert_eq!(n.checked, Some(checked));
        assert!(n.visible_bounds.unwrap().contains(at));
    }
}

#[test]
fn linked_methyl_to_cf3_updates_only_the_replaced_fixed_hydrogens() {
    for with_model in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let c = doc.add_atom("C", Point::default());
        let methyl = doc.add_atom("C", Point::new(30., 0.));
        let drawn_h = doc.add_atom("H", Point::new(-30., 0.));
        doc.add_bond(c, methyl, 1, "plain");
        doc.add_bond(c, drawn_h, 1, "plain");
        for (id, h) in [(c, 2), (methyl, 3)] {
            let a = doc.atom_mut(id).unwrap();
            a.explicit_h = h;
            a.label_h = h;
            a.no_implicit = true;
        }
        app.set_selection(vec![methyl]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        if with_model {
            let _ = app.studio3d_action(Action::SendTo2d);
            app.set_selection(vec![methyl]);
            let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        }
        let tab = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(tab.selection, [1]);
        let _ = app.studio3d_action(Action::SelectFragmentKind(
            super::super::structure::FragmentKind::Trifluoromethyl,
        ));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        let tab = app.tab.studio3d.as_ref().unwrap();
        assert!(tab.status.contains("Replaced CH₃"), "{}", tab.status);
        assert_eq!(tab.structure.atoms[tab.selection[0]].source, Some(methyl));
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        let root = doc.atom(methyl).unwrap();
        assert_eq!(
            (root.explicit_h, root.label_h, root.no_implicit),
            (0, 0, true)
        );
        assert_eq!(root.position, Point::new(30., 0.));
        assert_eq!(doc.atom(c).unwrap().explicit_h, 2);
        assert!(doc.bond_between(c, drawn_h).is_some());
        assert!(!doc.models[0].is_stale(doc));
        reshiki::chemistry::document::prepare(doc).unwrap();
        let reopened = Structure::from_document_model(doc, 0).unwrap();
        assert_eq!(
            reopened.atoms.iter().filter(|a| a.element == "F").count(),
            3
        );
        assert_eq!(
            reopened.atoms.iter().filter(|a| a.element == "H").count(),
            3
        );
        let _ = app.update(crate::app::Message::Undo);
        assert_eq!(app.tab.doc.atom(methyl).unwrap().explicit_h, 3);
        assert_eq!(app.tab.doc.atoms.len(), 3);
    }
}

fn open_ethyl_site(point: Point) -> (App, u64, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let other = doc.add_atom("C", Point::default());
    let methyl = doc.add_atom("C", point);
    doc.add_bond(other, methyl, 1, "plain");
    let a = doc.atom_mut(methyl).unwrap();
    a.explicit_h = 3;
    a.label_h = 3;
    a.no_implicit = true;
    app.set_selection(vec![methyl]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    (app, other, methyl)
}

#[test]
fn linked_methyl_spaces_terminal_branches_around_the_original_bond() {
    use super::super::structure::FragmentKind;
    for kind in [
        FragmentKind::Trifluoromethyl,
        FragmentKind::Carboxyl,
        FragmentKind::Nitro,
    ] {
        for at in [
            Point::new(30., 0.),
            Point::new(26., -15.),
            Point::new(-15., 26.),
        ] {
            let (mut app, scaffold, methyl) = open_ethyl_site(at);
            let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
            let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
            let _ = app.studio3d_action(Action::SendTo2d);
            let doc = &app.tab.doc;
            let start = doc.atom(methyl).unwrap().position;
            assert_eq!(start, at);
            assert_eq!(doc.atom(scaffold).unwrap().position, Point::default());
            let mut angles = doc
                .atoms
                .iter()
                .filter(|a| a.id != methyl)
                .map(|atom| {
                    let p = atom.position;
                    if atom.id != scaffold {
                        assert!(
                            (start.distance(p) - doc.drawing_style.bond_length_world).abs() < 1e-3
                        );
                    }
                    (p.y - start.y).atan2(p.x - start.x).to_degrees()
                })
                .collect::<Vec<_>>();
            angles.sort_by(f32::total_cmp);
            assert_eq!(
                angles.len(),
                if kind == FragmentKind::Trifluoromethyl {
                    4
                } else {
                    3
                }
            );
            for (&a, &b) in angles.iter().zip(angles.iter().cycle().skip(1)) {
                let gap = (b - a).rem_euclid(360.);
                assert!(
                    (gap - 360. / angles.len() as f32).abs() < 0.01,
                    "{kind:?} at {at:?}: {angles:?}"
                );
            }
        }
    }
}

#[test]
fn linked_methyl_history_returns_to_a_single_model_after_each_send() {
    use super::super::structure::FragmentKind;
    for kind in FragmentKind::GROUPS
        .into_iter()
        .chain(FragmentKind::RINGS)
        .filter(|k| k.replaces_methyl())
    {
        let (mut app, c, methyl) = open_ethyl_site(Point::new(30., 0.));
        let tab = app.tab.id;
        let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        for step in 0..5 {
            app.select_tab(app.tab_index(tab).unwrap());
            let original = step % 2 != 0;
            if step != 0 {
                let _ = app.studio3d_action(if original { Action::Undo } else { Action::Redo });
            }
            let studio = app.tab.studio3d.as_ref().unwrap();
            let expected = studio.structure.formula_unicode();
            let _ = app.studio3d_action(Action::SendTo2d);
            let doc = &app.tab.doc;
            assert_eq!(doc.models.len(), 1, "{kind:?} step {step}: {}", app.status);
            assert!(doc.bond_between(c, methyl).is_some());
            assert!(!doc.models[0].is_stale(doc));
            doc.validate().unwrap();
            reshiki::chemistry::document::prepare(doc).unwrap();
            let reopened = Structure::from_document_model(doc, 0).unwrap();
            assert_eq!(reopened.formula_unicode(), expected, "{kind:?} step {step}");
            assert_eq!(reopened.name, expected);
            let root = doc.atom(methyl).unwrap();
            if original {
                assert_eq!(root.element, "C");
                assert_eq!(
                    (root.explicit_h, root.no_implicit),
                    (3, true),
                    "{kind:?} step {step}"
                );
                assert_eq!(doc.atoms.len(), 2);
            } else if kind == FragmentKind::Hydroxyl {
                assert_eq!(root.element, "O");
                assert_eq!(doc.models[0].hydrogens.len(), 4);
            } else if kind == FragmentKind::Trifluoromethyl {
                assert_eq!(doc.atoms.iter().filter(|a| a.element == "F").count(), 3);
            }
        }
    }
}

#[test]
fn linked_methyl_preserves_the_saved_drawing_of_a_flattened_model() {
    use reshiki::models3d::{self, Drawn, Layout};
    let position = Point::new(15., 26.);
    let (mut app, _, methyl) = open_ethyl_site(position);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &mut app.tab.doc;
    let saved = Drawn::of(doc, &doc.models[0]);
    doc.atom_mut(methyl).unwrap().position = Point::new(25., -10.);
    doc.models[0].drawn = Some(saved.kept(doc, &doc.models[0]));
    doc.models[0].layout = Layout::View;
    app.set_selection(vec![methyl]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let _ = app.studio3d_action(Action::SelectFragmentKind(
        super::super::structure::FragmentKind::Hydroxyl,
    ));
    let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &mut app.tab.doc;
    assert_eq!(doc.models.len(), 1, "{}", app.status);
    assert_eq!(doc.models[0].layout, Layout::View);
    assert!(models3d::restore_drawing(doc, 0));
    assert!(doc.atom(methyl).unwrap().position.distance(position) < 0.001);
    assert_eq!(doc.atom(methyl).unwrap().element, "O");
}

#[test]
fn linked_methyl_to_phenyl_keeps_both_ring_bonds_pointing_away_from_the_scaffold() {
    let length = Document::default().drawing_style.bond_length_world;
    for sign in [1., -1.] {
        let position = Point::new(0.5 * length, sign * 0.8660254 * length);
        let (mut app, other, methyl) = open_ethyl_site(position);
        let _ = app.studio3d_action(Action::SelectFragmentKind(
            super::super::structure::FragmentKind::Phenyl,
        ));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        assert_eq!(doc.atoms.len(), 7);
        assert_eq!(doc.atom(other).unwrap().position, Point::default());
        assert_eq!(doc.atom(methyl).unwrap().position, position);
        for atom in &doc.atoms {
            if atom.id != other && atom.id != methyl {
                let p = atom.position;
                let along = (p.x - position.x) * position.x + (p.y - position.y) * position.y;
                assert!(along > 0., "ring folds back from {position:?} to {p:?}");
            }
        }
    }
}

#[test]
fn linked_methyl_keeps_winding_on_the_unchanged_tetrahedral_neighbor() {
    use super::super::structure::FragmentKind;
    use reshiki::document::AtomStereo;
    use reshiki::models3d::{self, ForceField, Hydrogen, Model3d, Placed};
    for (kind, display) in [
        (FragmentKind::Trifluoromethyl, "plain"),
        (FragmentKind::Hydroxyl, "plain"),
        (FragmentKind::Trifluoromethyl, "wedge"),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let center = doc.add_atom("C", Point::default());
        let mut placed = vec![Placed {
            id: center,
            xyz: [0.; 3],
        }];
        for (symbol, x, y, xyz) in [
            ("F", -18., -32., [0., 0.8, 1.1]),
            ("Cl", 18., -32., [0., 1., -1.4]),
            ("Br", -31., 18., [-1.6, -1.1, 0.]),
            ("C", 31., 18., [1.7, -1.2, 0.]),
        ] {
            let id = doc.add_atom(symbol, Point::new(x, y));
            doc.add_bond(center, id, 1, "plain");
            placed.push(Placed { id, xyz });
        }
        let methyl = placed[4].id;
        let stereo = AtomStereo {
            winding: "ccw".into(),
            neighbors: placed[1..].iter().map(|p| p.id).collect(),
        };
        if display == "plain" {
            doc.atom_mut(center).unwrap().stereo = Some(stereo.clone());
        } else {
            doc.bonds[3].display = display.into();
        }
        let hs = [[2.5, -0.6, 0.], [1.7, -1.8, 0.9], [1.7, -1.8, -0.9]].map(|xyz| Hydrogen {
            parent: methyl,
            xyz,
        });
        doc.models
            .push(Model3d::new(doc, placed, hs.to_vec(), ForceField::Mmff94s));
        models3d::require_version(doc);
        app.set_selection(vec![methyl]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let tab = app.tab.id;
        let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        assert!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .status
                .contains("Replaced")
        );
        for step in 0..3 {
            if step != 0 {
                let _ = app.studio3d_action(if step == 1 {
                    Action::Undo
                } else {
                    Action::Redo
                });
            }
            let _ = app.studio3d_action(Action::SendTo2d);
            let doc = &app.tab.doc;
            assert_eq!(
                doc.models.len(),
                1,
                "{kind:?} {display} step {step}: {}",
                app.status
            );
            assert_eq!(doc.bond_between(center, methyl).unwrap().1.display, display);
            if display == "plain" {
                assert_eq!(doc.atom(center).unwrap().stereo.as_ref(), Some(&stereo));
            }
            assert!(!doc.models[0].is_stale(doc));
            app.select_tab(app.tab_index(tab).unwrap());
        }
        let _ = app.studio3d_action(Action::Undo);
        for atom in &mut app.tab.studio3d.as_mut().unwrap().structure.atoms {
            atom.xyz[2] *= -1.;
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(
            app.tab.doc.models.len(),
            2,
            "{kind:?} {display}: {}",
            app.status
        );
    }
}

#[test]
fn newer_flat_drawing_edits_survive_a_fragment_update() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let c = app.tab.doc.add_atom("C", Point::default());
    let drawing = app.tab.id;
    app.set_selection(vec![c]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    s.attach_fragment(Some(0), super::super::structure::FragmentKind::Hydroxyl);
    app.select_tab(app.tab_index(drawing).unwrap());
    app.tab.doc.atom_mut(c).unwrap().element = "N".into();
    app.select_tab(app.tab_index(tab).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.atom(c).unwrap().element, "N");
    assert!(!app.tab.doc.models[0].contains(c));
    assert!(app.status.contains("separate"), "{}", app.status);
}

#[test]
fn linked_rebuild_resets_fixed_hydrogens_and_radicals_only_on_replaced_atoms() {
    for (fixed_h, radicals) in [(2, 0), (0, 2)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let c = doc.add_atom("C", Point::default());
        let n = doc.add_atom("N", Point::new(30., 0.));
        doc.add_bond(c, n, 1, "plain");
        for (id, h) in [(c, 3), (n, fixed_h)] {
            let a = doc.atom_mut(id).unwrap();
            a.explicit_h = h;
            a.no_implicit = true;
        }
        let nitrogen = doc.atom_mut(n).unwrap();
        nitrogen.radical_electrons = radicals;
        nitrogen.singlet = radicals == 2;
        app.set_selection(vec![n]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let _ = app.studio3d_action(Action::SelectAtomFromList(1));
        let _ = app.studio3d_action(Action::SubstituteSelected("O".into()));
        let s = &app.tab.studio3d.as_ref().unwrap().structure;
        assert!(s.bond_order_sum(1) <= 2);
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        let oxygen = doc.atom(n).unwrap();
        assert_eq!(oxygen.element, "O", "{}", app.status);
        assert_eq!((oxygen.explicit_h, oxygen.no_implicit), (0, false));
        assert_eq!((oxygen.radical_electrons, oxygen.singlet), (0, false));
        assert_eq!(doc.atom(c).unwrap().explicit_h, 3);
        assert!(doc.atom(c).unwrap().no_implicit);
    }
}

#[test]
fn linked_rebuild_places_sibling_fragments_in_separate_directions() {
    use super::super::structure::FragmentKind;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let c = app.tab.doc.add_atom("C", Point::default());
    app.set_selection(vec![c]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = &mut app.tab.studio3d.as_mut().unwrap().structure;
    // Replace two terminal hydrogens on methane.
    s.attach_fragment(Some(1), FragmentKind::Hydroxyl);
    s.attach_fragment(Some(1), FragmentKind::Amino);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 1, "{}", app.status);
    let center = doc.atom(c).unwrap().position;
    let length = doc.drawing_style.bond_length_world;
    let mut tips = Vec::new();
    for element in ["O", "N"] {
        let root = doc.atoms.iter().find(|a| a.element == element).unwrap();
        assert!(doc.bond_between(c, root.id).is_some());
        assert!((root.position.distance(center) - length).abs() < 0.001);
        tips.push(root.position);
    }
    assert!(tips[0].distance(tips[1]) > length);
}

// Check every face, including the implicit H omitted from the drawing's
// stereo comparison. A single correct triple can hide a misplaced fourth atom.
fn assert_lifted_windings(drawing: &Document, structure: &Structure, expected: usize) {
    let molecule = reshiki::chemistry::document::prepare(drawing).unwrap();
    let mut checked = 0;
    for (center, atom) in molecule.state.metadata.atoms.iter().enumerate() {
        if !matches!(atom.chiral_tag, 1 | 2) {
            continue;
        }
        let neighbors: Vec<_> = structure
            .bonds
            .iter()
            .filter_map(|bond| match (bond.a, bond.b) {
                (a, b) if a == center => Some(b),
                (a, b) if b == center => Some(a),
                _ => None,
            })
            .collect();
        let [a, b, c, d] = *neighbors.as_slice() else {
            panic!("expected four neighbors at {center}");
        };
        for face in [[a, b, c], [a, d, b], [a, c, d], [b, d, c]] {
            let [i, j, k] = face;
            assert_eq!(
                reshiki::qcdata::pyramidal_ccw([center, i, j, k].map(|n| structure.atoms[n].xyz)),
                Some(atom.chiral_tag == 2),
                "center {center}, face {face:?}",
            );
        }
        checked += 1;
    }
    assert_eq!(checked, expected);
}

#[test]
fn a_flat_or_outdated_glucose_updates_in_place_with_the_drawn_winding() {
    use crate::app::Message;
    use reshiki::{models3d, science::stereo_changes_strict};

    for linked in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let mut drawing = Document::from_json(include_bytes!(
            "../../../../tests/fixtures/model-face-handles/glucose-model.rsk"
        ))
        .unwrap();
        if linked {
            let legacy = drawing.clone();
            models3d::reconcile(&mut drawing, &legacy);
            models3d::set_display(&mut drawing, 0, models3d::Display::TwoD);
        } else {
            drawing.models.clear();
        }
        let oxygen = drawing.atoms[0].id;
        drawing.atoms[0].isotope = 18;
        if linked {
            assert!(drawing.models[0].is_stale(&drawing));
        }
        app.tab.doc = drawing.clone();
        app.set_selection(vec![oxygen]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.selection, [0]);
        let frame = studio.structure.to_qc_frame(0, 1).unwrap();
        assert_eq!(frame.isotopes[0], 18);
        assert_lifted_windings(&drawing, &studio.structure, 5);
        assert!(
            stereo_changes_strict(&drawing, &frame.drawing_atoms, &frame)
                .unwrap()
                .is_empty()
        );

        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.selected, [oxygen]);
        let saved = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(saved.models.len(), 1, "{}", app.status);
        assert_eq!(saved.atoms.len(), drawing.atoms.len(), "{}", app.status);
        assert_eq!(saved.bonds, drawing.bonds);
        for (atom, old) in saved.atoms.iter().zip(&drawing.atoms) {
            assert_eq!(atom.id, old.id);
            assert_eq!(atom.position, old.position);
            assert_eq!(atom.stereo, old.stereo);
            assert_eq!(atom.isotope, old.isotope);
        }
        assert!(!saved.models[0].is_stale(&saved));
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, drawing);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, saved);
    }
}

#[test]
fn implicit_hydrogens_complete_shallow_and_foreshortened_stereocenters() {
    for (json, centers) in [
        (
            include_bytes!(
                "../../../../tests/fixtures/chemical-naming-rust/r-lactic-rust-native.rsk"
            )
            .as_slice(),
            1,
        ),
        (
            include_bytes!("../../../../tests/fixtures/stereo-repeat/glucose-input.rsk").as_slice(),
            5,
        ),
    ] {
        let drawing = Document::from_json(json).unwrap();
        let structure = Structure::from_document_2d(&drawing, &drawing.all_ids()).unwrap();
        assert_lifted_windings(&drawing, &structure, centers);
    }
}

#[test]
fn a_fourth_substituent_and_stored_winding_survive_the_initial_studio_lift() {
    use reshiki::science::stereo_changes_strict;
    for mark in ["wedge", "hash", "cw", "ccw", "wavy"] {
        let mut doc = Document::default();
        let center = doc.add_atom("C", Point::default());
        let neighbors = [
            ("Cl", 18., -32.),
            ("Br", -31., 18.),
            ("I", 31., 18.),
            ("F", -18., -32.),
        ]
        .map(|(element, x, y)| {
            let id = doc.add_atom(element, Point::new(x, y));
            let display = if element == "F" && !matches!(mark, "cw" | "ccw") {
                mark
            } else {
                "plain"
            };
            doc.add_bond(center, id, 1, display);
            id
        });
        if matches!(mark, "cw" | "ccw") {
            let mut order = neighbors.to_vec();
            order.swap(0, 2);
            doc.atom_mut(center).unwrap().stereo = Some(reshiki::document::AtomStereo {
                winding: mark.into(),
                neighbors: order,
            });
        }
        let structure = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
        if mark == "wavy" {
            assert_eq!(
                structure
                    .atoms
                    .iter()
                    .map(|atom| atom.xyz[2])
                    .collect::<Vec<_>>(),
                [0.04, -0.04, 0.04, -0.04, 0.04]
            );
            continue;
        }
        assert_lifted_windings(&doc, &structure, 1);
        let frame = structure.to_qc_frame(0, 1).unwrap();
        assert!(
            stereo_changes_strict(&doc, &frame.drawing_atoms, &frame)
                .unwrap()
                .is_empty(),
            "{mark}"
        );
    }
}

#[test]
fn lifting_a_chain_places_hydrogens_exactly_like_manual_completion() {
    let mut doc = Document::default();
    let mut previous = None;
    for i in 0..64 {
        let element = if i == 63 { "O" } else { "C" };
        let id = doc.add_atom(element, Point::new(i as f32 * 26., (i % 2) as f32 * 15.));
        if let Some(other) = previous {
            doc.add_bond(other, id, if i == 3 { 2 } else { 1 }, "plain");
        }
        previous = Some(id);
    }
    let lifted = Structure::from_document_2d(&doc, &doc.all_ids()).unwrap();
    let mut manual = lifted.clone();
    manual.atoms.truncate(doc.atoms.len());
    manual.bonds.truncate(doc.bonds.len());
    assert_eq!(manual.add_hydrogens(), 126);
    assert_eq!(lifted.bonds, manual.bonds);
    assert_eq!(lifted.atoms, manual.atoms);
}

#[test]
fn flat_ethane_opens_with_all_hydrogens_and_returns_to_the_same_carbons() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let c1 = doc.add_atom("C", Point::default());
    let c2 = doc.add_atom("C", Point::new(30., 0.));
    doc.add_bond(c1, c2, 1, "plain");
    app.set_selection(vec![c1]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = &app.tab.studio3d.as_ref().unwrap().structure;
    assert_eq!(s.to_qc_frame(0, 1).unwrap().positions_angstrom.len(), 8);
    assert_eq!(s.name, "C₂H₆");
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.atoms.len(), 2);
    let reopened = Structure::from_document_model(doc, 0).unwrap();
    assert_eq!(reopened.atoms.len(), 8);
    for (i, source) in [c1, c2].into_iter().enumerate() {
        assert_eq!(reopened.atoms[i].source, Some(source));
        assert_eq!(
            reopened
                .bonds
                .iter()
                .filter(|b| b.a == i && reopened.atoms[b.b].element == "H")
                .count(),
            3
        );
    }
}

#[test]
fn flat_drawing_honors_fixed_h_counts_and_keeps_drawn_deuterium() {
    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let d = doc.add_atom("H", Point::new(30., 0.));
    doc.atom_mut(d).unwrap().isotope = 2;
    doc.add_bond(c, d, 1, "plain");
    doc.atom_mut(c).unwrap().no_implicit = true;
    for count in [1, 0] {
        doc.atom_mut(c).unwrap().explicit_h = count;
        let s = Structure::from_document_2d(&doc, &[c, d]).unwrap();
        assert_eq!(s.atoms.len(), 2 + count as usize);
        assert_eq!(s.atoms[1].source, Some(d));
        assert_eq!(s.atoms[1].isotope, Some(2));
        assert_eq!(s.bonds.len(), 1 + count as usize);
    }
}

fn open_cis_butene(explicit: bool) -> (App, [u64; 4]) {
    use reshiki::models3d::{self, ForceField, Hydrogen, Model3d, Placed};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let coords = [
        [-1.5, 1., 0.],
        [-0.67, 0., 0.],
        [0.67, 0., 0.],
        [1.5, 1., 0.],
    ];
    let ids = coords.map(|[x, y, _]| doc.add_atom("C", Point::new(x * 28., -y * 28.)));
    doc.add_bond(ids[0], ids[1], 1, "plain");
    doc.add_bond(ids[2], ids[1], 2, "plain");
    doc.add_bond(ids[2], ids[3], 1, "plain");
    if explicit {
        let double = &mut doc.bonds[1];
        double.stereo = Some("cis".into());
        double.stereo_authoritative = true;
        double.stereo_atoms = vec![ids[3], ids[0]];
    }
    let sites = ids
        .into_iter()
        .zip(coords)
        .rev()
        .map(|(id, xyz)| Placed { id, xyz })
        .collect();
    let mut hydrogens = Vec::new();
    for (sign, end, alkene) in [(-1., 0, 1), (1., 3, 2)] {
        for xyz in [
            [sign * 2.5, 0.7, 0.],
            [sign * 1.3, 1.6, 0.9],
            [sign * 1.3, 1.6, -0.9],
        ] {
            hydrogens.push(Hydrogen {
                parent: ids[end],
                xyz,
            });
        }
        hydrogens.push(Hydrogen {
            parent: ids[alkene],
            xyz: [sign * 1.1, -1., 0.],
        });
    }
    doc.models
        .push(Model3d::new(doc, sites, hydrogens, ForceField::Mmff94s));
    models3d::require_version(doc);
    doc.validate().unwrap();
    reshiki::chemistry::document::prepare(doc).unwrap();
    app.set_selection(vec![ids[0]]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    (app, ids)
}

#[test]
fn linked_substitution_keeps_the_alkene_and_its_stereo_controls() {
    use super::super::structure::FragmentKind;
    for kind in [FragmentKind::Hydroxyl, FragmentKind::Trifluoromethyl] {
        let (mut app, ids) = open_cis_butene(true);
        let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.status.contains("Replaced"), "{}", studio.status);
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{kind:?}: {}", app.status);
        let (_, double) = doc.bond_between(ids[2], ids[1]).unwrap();
        assert_eq!(double.stereo.as_deref(), Some("cis"));
        assert!(double.stereo_authoritative);
        assert_eq!(double.stereo_atoms, [ids[3], ids[0]]);
        assert_eq!(
            doc.atom(ids[0]).unwrap().element,
            if kind == FragmentKind::Hydroxyl {
                "O"
            } else {
                "C"
            }
        );
        doc.validate().unwrap();
        reshiki::chemistry::document::prepare(doc).unwrap();
    }
}

#[test]
fn severing_a_stereo_control_or_changing_the_double_order_keeps_the_drawn_isomer() {
    for (explicit, sever) in [(true, true), (true, false), (false, true), (false, false)] {
        let (mut app, ids) = open_cis_butene(explicit);
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.selection = if sever {
            [ids[0], ids[1]]
        } else {
            [ids[1], ids[2]]
        }
        .iter()
        .map(|id| {
            studio
                .structure
                .atoms
                .iter()
                .position(|a| a.source == Some(*id))
                .unwrap()
        })
        .collect();
        let _ = app.studio3d_action(if sever {
            Action::RemoveSelectedBond
        } else {
            Action::SetSelectedBond(1)
        });
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 2, "sever={sever}: {}", app.status);
        let double = doc.bond_between(ids[2], ids[1]).unwrap().1;
        assert_eq!(double.order, 2);
        if explicit {
            assert_eq!(double.stereo_atoms, [ids[3], ids[0]]);
        }
        assert!(doc.bond_between(ids[0], ids[1]).is_some());
        doc.validate().unwrap();
    }
}

#[test]
fn drawn_alkene_survives_undo_of_an_aldehyde_but_rejects_inversion() {
    use super::super::structure::FragmentKind;
    let (mut app, ids) = open_cis_butene(false);
    let tab = app.tab.id;
    let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Aldehyde));
    for action in [
        Action::AttachActiveFragmentToSelected,
        Action::Undo,
        Action::Redo,
    ] {
        let _ = app.studio3d_action(action);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
        assert_eq!(app.tab.doc.bond_between(ids[1], ids[2]).unwrap().1.order, 2);
        app.select_tab(app.tab_index(tab).unwrap());
    }
    let _ = app.studio3d_action(Action::Undo);
    let structure = &mut app.tab.studio3d.as_mut().unwrap().structure;
    structure
        .atoms
        .iter_mut()
        .find(|a| a.source == Some(ids[0]))
        .unwrap()
        .xyz[1] *= -1.;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 2, "{}", app.status);
}

#[test]
fn sending_a_bond_edit_after_substitution_keeps_the_same_fluorines_on_undo() {
    use super::super::structure::FragmentKind;
    for delete_h in [false, true] {
        let (mut app, _, _) = open_ethyl_site(Point::new(30., 0.));
        let tab = app.tab.id;
        let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Trifluoromethyl));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        let studio = app.tab.studio3d.as_mut().unwrap();
        let site = studio
            .structure
            .atoms
            .iter()
            .position(|a| a.element == if delete_h { "H" } else { "F" })
            .unwrap();
        if delete_h {
            studio.selection = vec![site];
        } else {
            studio.selection.push(site);
        }
        let _ = app.studio3d_action(if delete_h {
            Action::DeleteSelected
        } else {
            Action::RemoveSelectedBond
        });
        let _ = app.studio3d_action(Action::SendTo2d);
        let fluorines = |doc: &Document| {
            doc.atoms
                .iter()
                .filter(|a| a.element == "F")
                .map(|a| a.id)
                .collect::<Vec<_>>()
        };
        let ids = fluorines(&app.tab.doc);
        assert_eq!(ids.len(), 3, "{}", app.status);
        app.select_tab(app.tab_index(tab).unwrap());
        let _ = app.studio3d_action(Action::Undo);
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "delete_h={delete_h}: {}", app.status);
        assert_eq!(ids, fluorines(doc), "delete_h={delete_h}: {}", app.status);
        assert!(!doc.models[0].is_stale(doc));
    }
}

#[test]
fn studio_undo_restores_a_drawn_hydrogen_after_sending_its_deletion() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let c = doc.add_atom("C", Point::default());
    let other = doc.add_atom("C", Point::new(-30., 0.));
    let h = doc.add_atom("H", Point::new(30., 0.));
    doc.add_bond(c, other, 1, "plain");
    doc.add_bond(c, h, 1, "plain");
    let scaffold = doc.atom_mut(c).unwrap();
    scaffold.no_implicit = true;
    scaffold.explicit_h = 2;
    scaffold.label_h = 2;
    app.set_selection(vec![h]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let _ = app.studio3d_action(Action::SendTo2d);
    app.select_tab(app.tab_index(tab).unwrap());
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.selection = vec![
        studio
            .structure
            .atoms
            .iter()
            .position(|a| a.source == Some(h))
            .unwrap(),
    ];
    let _ = app.studio3d_action(Action::DeleteSelected);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(app.tab.doc.atom(h).is_none(), "{}", app.status);
    app.select_tab(app.tab_index(tab).unwrap());
    let _ = app.studio3d_action(Action::Undo);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.models.len(), 1, "{}", app.status);
    let restored = doc
        .atoms
        .iter()
        .find(|a| a.element == "H")
        .expect("drawn H");
    assert!(doc.bond_between(c, restored.id).is_some());
    assert_eq!(doc.atom(c).unwrap().explicit_h, 2);
}

#[test]
fn undoing_a_drawing_deletion_resumes_the_flat_studio_edit() {
    let (mut app, other, methyl) = open_ethyl_site(Point::new(30., 0.));
    let studio = app.tab.id;
    let drawing = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .origin
        .as_ref()
        .unwrap()
        .tab;
    let _ = app.studio3d_action(Action::ToggleFreezeSelected);
    app.select_tab(app.tab_index(drawing).unwrap());
    let before = app.tab.doc.clone();
    app.tab.doc.delete(&[other, methyl]);
    app.changed(before);
    let empty = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::default());
    app.changed(empty);
    app.step_history(false);
    app.step_history(false);
    app.step_history(true);
    app.step_history(false);
    app.set_selection(vec![methyl]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(app.tab.id, studio);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.frozen_count(),
        1
    );
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.atoms.len(), 2, "{}", app.status);
    assert!(app.tab.doc.models[0].contains(methyl));
}

#[test]
fn only_redo_of_the_original_insertion_can_resume_a_removed_source() {
    for redraw in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let drawing = app.tab.id;
        let before = app.tab.doc.clone();
        let atom = app.tab.doc.add_atom("O", Point::default());
        app.changed(before);
        app.set_selection(vec![atom]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.id;
        assert_ne!(studio, drawing);
        app.select_tab(app.tab_index(drawing).unwrap());
        app.step_history(false);
        assert!(app.tab.doc.atoms.is_empty());
        if redraw {
            let before = app.tab.doc.clone();
            assert_eq!(app.tab.doc.add_atom("O", Point::default()), atom);
            app.changed(before);
            app.step_history(false);
        }
        app.step_history(true);
        app.set_selection(vec![atom]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert!(app.active_is_studio3d());
        assert_eq!(app.tab.id == studio, !redraw);
    }
}

#[test]
fn a_new_flat_molecule_reusing_deleted_ids_does_not_receive_the_old_edit() {
    use super::super::structure::FragmentKind;
    let (mut app, other, methyl) = open_ethyl_site(Point::new(30., 0.));
    let tab = app.tab.id;
    let drawing = app
        .tab
        .studio3d
        .as_ref()
        .unwrap()
        .origin
        .as_ref()
        .unwrap()
        .tab;
    let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Hydroxyl));
    let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
    app.select_tab(app.tab_index(drawing).unwrap());
    let mut redrawn = app.tab.doc.clone();
    app.tab.doc.delete(&[other, methyl]);
    app.changed(redrawn.clone());
    assert!(app.tab.doc.atoms.is_empty());
    redrawn.translate(&[other, methyl], 280., 0.);
    let empty = std::mem::replace(&mut app.tab.doc, redrawn);
    app.changed(empty);
    app.select_tab(app.tab_index(tab).unwrap());
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = &app.tab.doc;
    assert_eq!(doc.atom(methyl).unwrap().element, "C", "{}", app.status);
    assert!(!doc.models[0].contains(methyl));
    assert!(doc.atoms.iter().any(|a| a.element == "O"));
}

#[test]
fn linked_formula_titles_follow_atom_edits_without_renaming_saved_or_custom_structures() {
    use super::super::{Tool, ViewportEvent};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let carbon = doc.add_atom("C", Point::default());
    let other = doc.add_atom("C", Point::new(doc.drawing_style.bond_length_world, 0.));
    doc.add_bond(carbon, other, 1, "plain");
    app.set_selection(vec![carbon]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(app.tab.name(), "C₂H₆");
    for (action, title) in [
        (Action::RemoveHydrogens, "C₂"),
        (Action::AddHydrogens, "C₂H₆"),
        (Action::Undo, "C₂"),
        (Action::Redo, "C₂H₆"),
        (Action::RemoveHydrogens, "C₂"),
        (Action::SelectAtomFromList(1), "C₂"),
        (Action::DeleteSelected, "C"),
        (Action::Undo, "C₂"),
        (Action::SetTool(Tool::Erase), "C₂"),
        (
            Action::Viewport(ViewportEvent::ClickAtom {
                index: 1,
                additive: false,
                alt: false,
            }),
            "C",
        ),
        (Action::Undo, "C₂"),
    ] {
        let _ = app.studio3d_action(action);
        let structure = &app.tab.studio3d.as_ref().unwrap().structure;
        assert_eq!(structure.formula_unicode(), title);
        assert_eq!(app.tab.name(), title);
    }
    let _ = app.studio3d_action(Action::SetTool(Tool::Select));
    let _ = app.studio3d_action(Action::SelectAtomFromList(1));
    let _ = app.studio3d_action(Action::SetAtomIsotopeInput("13".into()));
    let _ = app.studio3d_action(Action::ApplyAtomProperties);
    let s = &app.tab.studio3d.as_ref().unwrap().structure;
    assert_ne!(s.name, "C₂");
    assert_eq!(s.name, s.formula_unicode());
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(app.tab.name(), "C₂");
    let _ = app.studio3d_action(Action::SubstituteSelected("N".into()));
    let s = &app.tab.studio3d.as_ref().unwrap().structure;
    assert!(s.formula_unicode().contains('N'));
    assert_eq!(s.name, s.formula_unicode());
    assert!(App::studio3d_default_filename(&s.name).contains('N'));

    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.saved_path = Some("sample.rsk3d".into());
    let title = studio.structure.name.clone();
    studio.selection = vec![1];
    let _ = app.studio3d_action(Action::DeleteSelected);
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.structure.name, title);
    studio.saved_path = None;
    studio.structure.name = "Sample A".into();
    let _ = app.studio3d_action(Action::AddHydrogens);
    assert_eq!(app.tab.name(), "Sample A");
}

#[test]
fn linked_toluene_substitution_and_history_keep_the_drawing_and_formula_title_in_sync() {
    use super::super::structure::FragmentKind;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let ring: Vec<_> = (0..6)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / 6.;
            doc.add_atom("C", Point::new(30. * a.cos(), 30. * a.sin()))
        })
        .collect();
    for i in 0..6 {
        doc.add_bond(
            ring[i],
            ring[(i + 1) % 6],
            if i % 2 == 0 { 2 } else { 1 },
            "plain",
        );
    }
    let methyl = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(ring[0], methyl, 1, "plain");
    app.set_selection(vec![methyl]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    assert_eq!(app.tab.name(), "C₇H₈");
    assert_eq!(app.tab.studio3d.as_ref().unwrap().selection, [6]);
    let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Trifluoromethyl));
    for (action, title, fluorines) in [
        (Action::AttachActiveFragmentToSelected, "C₇H₅F₃", 3),
        (Action::Undo, "C₇H₈", 0),
        (Action::Redo, "C₇H₅F₃", 3),
    ] {
        let _ = app.studio3d_action(action);
        assert_eq!(app.tab.name(), title);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.selection.len(), 1);
        let selected = &studio.structure.atoms[studio.selection[0]];
        assert_eq!(selected.source, Some(methyl));
        assert_eq!(
            studio.atom_coord_inputs,
            selected.xyz.map(super::super::format_atom_coord)
        );
        let _ = app.studio3d_action(Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        assert_eq!(doc.atoms.len(), 7 + fluorines);
        assert_eq!(
            doc.atoms.iter().filter(|a| a.element == "F").count(),
            fluorines
        );
        assert!(doc.bond_between(ring[0], methyl).is_some());
        let reopened = Structure::from_document_model(doc, 0).unwrap();
        assert_eq!(reopened.formula_unicode(), title);
        assert_eq!(reopened.name, title);
        reshiki::chemistry::document::prepare(doc).unwrap();
        app.select_tab(app.tab_index(tab).unwrap());
    }
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.structure.name = "Sample A".into();
    let h = studio
        .structure
        .atoms
        .iter()
        .position(|a| a.element == "H")
        .unwrap();
    studio.place_fragment(Some(h), [0.; 3]);
    assert_eq!(app.tab.name(), "Sample A");
}

#[test]
fn sending_after_reopen_relinks_history_without_changing_the_opened_file() {
    use super::super::structure::FragmentKind;
    for undo_first in [true, false] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        // Give the two drawings overlapping, nonidentical ID ranges.
        doc.add_atom("Ne", Point::new(-400., 0.));
        let l = doc.drawing_style.bond_length_world;
        let c = doc.add_atom("C", Point::default());
        let methyl = doc.add_atom("C", Point::new(l, 0.));
        let h = doc.add_atom("H", Point::new(-l, 0.));
        doc.add_bond(c, methyl, 1, "plain");
        doc.add_bond(c, h, 1, "plain");
        app.set_selection(vec![methyl]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.id;
        let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Phenyl));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        let _ = app.studio3d_action(Action::SendTo2d);
        let source = app.tab.id;
        let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        app.show_opened(reopened.clone(), None);
        let mut destination = None;
        for i in 0..5 {
            app.select_tab(app.tab_index(studio).unwrap());
            let undo = (i % 2 == 0) == undo_first;
            if i > 0 || undo {
                let _ = app.studio3d_action(if undo { Action::Undo } else { Action::Redo });
            }
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_ne!(app.tab.id, source);
            assert_eq!(*destination.get_or_insert(app.tab.id), app.tab.id);
            let doc = &app.tab.doc;
            assert_eq!(doc.models.len(), 1, "{undo_first} step {i}, {}", app.status);
            assert!(!doc.models[0].is_stale(doc));
            assert_eq!(
                doc.atoms.iter().filter(|a| a.element == "C").count(),
                if undo { 2 } else { 7 }
            );
            assert_eq!(doc.atoms.iter().filter(|a| a.element == "H").count(), 1);
            doc.validate().unwrap();
            assert_eq!(app.strip().find(|t| t.id == source).unwrap().doc, reopened);
        }
    }
}

#[test]
fn restoring_the_original_drawing_places_new_ring_and_terminal_bonds_in_its_frame() {
    use super::super::structure::FragmentKind;
    use crate::app::{Message, models3d::Action as ModelAction};
    use reshiki::models3d::Layout;
    let l = Document::default().drawing_style.bond_length_world;
    for kind in [FragmentKind::Phenyl, FragmentKind::Trifluoromethyl] {
        for angle in [0.0_f32, 90., 180.] {
            let (mut app, c, methyl) = open_ethyl_site(Point::new(l, 0.));
            let _ = app.studio3d_action(Action::SendTo2d);
            let (sin, cos) = (0.5 * angle.to_radians()).sin_cos();
            app.tab.doc.models[0].rotation = [cos, 0., 0., sin];
            app.set_selection(vec![methyl]);
            let _ = app.update(Message::Models3d(ModelAction::Flatten));
            assert_eq!(app.tab.doc.models[0].layout, Layout::View);
            let projected = app.tab.doc.atom(methyl).unwrap().position;
            app.set_selection(vec![methyl]);
            let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
            let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
            let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
            let _ = app.studio3d_action(Action::SendTo2d);
            let file = app.tab.doc.file_json().unwrap();
            app.tab.doc = Document::from_native_file(&file).unwrap();
            let frame = app.tab.doc.models[0].frame_positions();
            assert_eq!(app.tab.doc.atom(methyl).unwrap().position, projected);
            app.set_selection(vec![methyl]);
            let _ = app.update(Message::Models3d(ModelAction::Layout(Layout::Original)));
            let d = &app.tab.doc;
            assert_eq!(d.models[0].layout, Layout::Original);
            assert_eq!(frame, d.models[0].frame_positions());
            assert!(d.atom(c).unwrap().position.distance(Point::default()) < 0.001);
            assert!(d.atom(methyl).unwrap().position.distance(Point::new(l, 0.)) < 0.001);
            for b in &d.bonds {
                let a = d.atom(b.a).unwrap().position;
                let z = d.atom(b.b).unwrap().position;
                let length = a.distance(z) / l;
                assert!(
                    (length - 1.).abs() < 0.02,
                    "{kind:?} {angle}° {a:?} to {z:?} has length {length}"
                );
            }
            for a in &d.atoms {
                if a.id != c && a.id != methyl {
                    assert!(
                        a.position.x >= l - 0.001,
                        "{kind:?} {angle}° {:?}",
                        a.position
                    );
                }
            }
        }
    }
}

fn add_ortho_xylene(d: &mut Document) -> ([u64; 6], [u64; 2]) {
    let l = d.drawing_style.bond_length_world;
    let at = |i: usize, r: f32| {
        let angle = std::f32::consts::TAU * i as f32 / 6.;
        Point::new(r * l * angle.cos(), r * l * angle.sin())
    };
    let ring = std::array::from_fn(|i| d.add_atom("C", at(i, 1.)));
    for i in 0..6 {
        d.add_bond(
            ring[i],
            ring[(i + 1) % 6],
            if i % 2 == 0 { 2 } else { 1 },
            "plain",
        );
    }
    let pair = [0, 1].map(|i| {
        let site = d.add_atom("C", at(i, 2.));
        d.add_bond(ring[i], site, 1, "plain");
        site
    });
    (ring, pair)
}

#[test]
fn adjacent_substitutions_avoid_a_ring_clash_and_overlapping_fluorine_labels() {
    use super::super::structure::{FragmentKind, len3, sub3};
    for kind in [FragmentKind::Trifluoromethyl, FragmentKind::Phenyl] {
        for reverse in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            let d = &mut app.tab.doc;
            let l = d.drawing_style.bond_length_world;
            let (ring, mut pair) = add_ortho_xylene(d);
            let original = ring.map(|id| d.atom(id).unwrap().position);
            if reverse {
                pair.reverse();
            }
            app.set_selection(vec![pair[0]]);
            let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
            let tab = app.tab.id;
            for site in pair {
                app.select_tab(app.tab_index(tab).unwrap());
                let studio = app.tab.studio3d.as_mut().unwrap();
                let index = studio
                    .structure
                    .atoms
                    .iter()
                    .position(|a| a.source == Some(site))
                    .unwrap();
                studio.select_atom(index);
                let plan = studio.structure.fragment_plan(Some(index), kind);
                if kind == FragmentKind::Phenyl {
                    for (n, &(_, xyz)) in plan.atoms.iter().enumerate() {
                        for (i, a) in studio.structure.atoms.iter().enumerate() {
                            if plan.removed.contains(&i) || (n == 0 && a.xyz == plan.parent_pos) {
                                continue;
                            }
                            let distance = len3(sub3(xyz, a.xyz));
                            assert!(distance > 1.8, "{site} {n} to {i} is {distance} Å");
                        }
                    }
                }
                let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
                let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
                let s = &app.tab.studio3d.as_ref().unwrap().structure;
                let start = s.atoms.len() - plan.atoms.len();
                assert_eq!(s.atoms[start].xyz, plan.center);
                for (a, (_, xyz)) in s.atoms[start..].iter().zip(plan.atoms) {
                    assert_eq!(a.xyz, xyz);
                }
                let _ = app.studio3d_action(Action::SendTo2d);
                assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
            }
            let doc = &app.tab.doc;
            for (i, &id) in ring.iter().enumerate() {
                assert_eq!(doc.atom(id).unwrap().position, original[i]);
            }
            if kind == FragmentKind::Trifluoromethyl {
                let fluorines = doc
                    .atoms
                    .iter()
                    .filter(|a| a.element == "F")
                    .collect::<Vec<_>>();
                assert_eq!(fluorines.len(), 6);
                for (i, a) in fluorines.iter().enumerate() {
                    for b in &fluorines[i + 1..] {
                        assert!(a.position.distance(b.position) > 0.85 * l);
                    }
                }
            }
        }
    }
}

#[test]
fn replacing_a_drawn_hydrogen_returns_to_the_same_side_on_redo() {
    use super::super::structure::FragmentKind;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let length = doc.drawing_style.bond_length_world;
    let c = doc.add_atom("C", Point::new(-length, 0.));
    let center = doc.add_atom("C", Point::default());
    let h = doc.add_atom("H", Point::new(length, 0.));
    doc.add_bond(c, center, 1, "plain");
    doc.add_bond(center, h, 1, "plain");
    let a = doc.atom_mut(center).unwrap();
    a.no_implicit = true;
    a.explicit_h = 2;
    a.label_h = 2;
    app.set_selection(vec![h]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Hydroxyl));
    let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
    let _ = app.studio3d_action(Action::SendTo2d);
    let oxygen_position = |doc: &Document| {
        doc.atoms
            .iter()
            .find(|a| a.element == "O")
            .unwrap()
            .position
    };
    let first = oxygen_position(&app.tab.doc);
    for action in [Action::Undo, Action::Redo] {
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(action);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1);
    }
    assert_eq!(oxygen_position(&app.tab.doc), first);
}

#[test]
fn resending_adjacent_groups_after_reopening_preserves_the_ring_and_each_arm() {
    use super::super::structure::FragmentKind::{Phenyl, Trifluoromethyl};
    for first in [Phenyl, Trifluoromethyl] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        // Old drawing IDs overlap with different sites in a new document.
        doc.add_atom("Ne", Point::new(-480., 0.));
        doc.drawing_style.set_bond_length(19.2);
        let (_, pair) = add_ortho_xylene(doc);
        app.set_selection(vec![pair[0]]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let studio = app.tab.id;
        for (id, kind) in pair.into_iter().zip([first, Trifluoromethyl]) {
            let s = app.tab.studio3d.as_mut().unwrap();
            let i = s
                .structure
                .atoms
                .iter()
                .position(|a| a.source == Some(id))
                .unwrap();
            s.select_atom(i);
            let _ = app.studio3d_action(Action::SelectFragmentKind(kind));
            let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        let source = app.tab.id;
        let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        // Compare by the actual 3D site, not by atom list or frame order.
        let layout = |d: &Document| {
            let m = &d.models[0];
            let mut sites = m
                .atoms
                .iter()
                .zip(m.geometry_sources())
                .map(|(a, id)| (a.xyz, d.atom(id.unwrap()).unwrap().position))
                .collect::<Vec<_>>();
            let origin = sites[0].1;
            let l = d.drawing_style.bond_length_world;
            for (_, p) in &mut sites {
                *p = Point::new((p.x - origin.x) / l, (p.y - origin.y) / l);
            }
            sites
        };
        let expected = layout(&reopened);
        assert_eq!(expected.len(), if first == Phenyl { 16 } else { 14 });
        app.show_opened(reopened.clone(), None);
        let mut dest = None;
        for (n, action) in [
            None,
            Some(Action::Undo),
            Some(Action::Undo),
            Some(Action::Redo),
            Some(Action::Redo),
        ]
        .into_iter()
        .enumerate()
        {
            app.select_tab(app.tab_index(studio).unwrap());
            if let Some(action) = action {
                let _ = app.studio3d_action(action);
            }
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_ne!(app.tab.id, source);
            assert_eq!(*dest.get_or_insert(app.tab.id), app.tab.id);
            let d = &app.tab.doc;
            assert_eq!(d.models.len(), 1, "{}", app.status);
            assert!(!d.models[0].is_stale(d));
            let actual = layout(d);
            if n == 0 || n == 4 {
                assert_eq!(actual.len(), expected.len());
            }
            for (xyz, p) in &actual {
                let (_, q) = expected.iter().find(|(a, _)| a == xyz).unwrap();
                assert!(
                    p.distance(*q) < 1e-4,
                    "{first:?} step {n} at {xyz:?}: {p:?} vs {q:?}"
                );
            }
            assert_eq!(app.strip().find(|t| t.id == source).unwrap().doc, reopened);
        }
    }
}

#[test]
fn a_detached_flat_drawing_keeps_its_site_for_unsent_branches_but_reprojects_moved_atoms() {
    use super::super::structure::FragmentKind;
    for moved in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let d = &mut app.tab.doc;
        d.add_atom("Ne", Point::new(-400., 0.));
        let c = d.add_atom("C", Point::new(12., 15.));
        let methyl = d.add_atom(
            "C",
            Point::new(12., 15. + d.drawing_style.bond_length_world),
        );
        d.add_bond(c, methyl, 1, "plain");
        let source = app.tab.id;
        app.set_selection(vec![methyl]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let _ = app.studio3d_action(Action::SelectFragmentKind(FragmentKind::Trifluoromethyl));
        let _ = app.studio3d_action(Action::AttachActiveFragmentToSelected);
        if moved {
            for a in &mut app.tab.studio3d.as_mut().unwrap().structure.atoms {
                a.xyz[1] = -a.xyz[1];
            }
        }
        app.tabs.background.retain(|t| t.id != source);
        let _ = app.studio3d_action(Action::SendTo2d);
        let d = &app.tab.doc;
        assert_eq!(d.models.len(), 1, "{}", app.status);
        assert_eq!(d.atoms.len(), 5);
        let [c, root] = [0, 1].map(|i| d.atoms[i].position);
        assert_eq!(c.y > root.y, moved);
        if !moved {
            let l = d.drawing_style.bond_length_world;
            for bond in &d.bonds {
                let length = d
                    .atom(bond.a)
                    .unwrap()
                    .position
                    .distance(d.atom(bond.b).unwrap().position);
                assert!((length - l).abs() < 0.001, "bond {bond:?}: {length} vs {l}");
            }
        }
    }
}

#[test]
fn unchanged_linked_update_preserves_appearance_and_clean_drawing() {
    use reshiki::models3d::{Look, Style};
    for preset in [Preset::Ethanol, Preset::NaCl] {
        for style in Style::ALL {
            let (mut app, _) = App::new();
            let _ = app.studio3d_action(Action::OpenNewTab);
            let _ = app.studio3d_action(Action::LoadPreset(preset));
            let _ = app.studio3d_action(Action::SendTo2d);
            let model = &mut app.tab.doc.models[0];
            model.style = style;
            model.look = Look::Glossy;
            model.copy_opacity = 0.75;
            let atom = model.linked_atoms[0];
            app.tab.saved = app.tab.doc.clone();
            app.tab.forget_unsaved();
            assert!(!app.dirty());
            let _ = app.studio3d_action(Action::OpenLinkedModel(atom));
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.copy_opacity, 0.75);
            assert_eq!(studio.look, Look::Glossy);
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_eq!(
                app.tab.doc.file_json().unwrap(),
                app.tab.saved.file_json().unwrap(),
                "{preset:?} {style:?}"
            );
            assert!(!app.dirty());
        }
    }
}

#[test]
fn standalone_studio_sends_to_last_drawing_and_keeps_the_other_one_clean() {
    let (mut app, _) = App::new();
    let first = app.tab.id;
    app.add_tab();
    let second = app.tab.id;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
    assert_eq!(app.studio_send_target(None), app.tab_index(second));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, second);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert!(!app.strip().find(|t| t.id == first).unwrap().dirty());
}

fn linked_chain() -> (App, [u64; 4]) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let ids = [(0., "C"), (42., "C"), (84., "C"), (126., "O")]
        .map(|(x, element)| app.tab.doc.add_atom(element, Point::new(x, 0.)));
    for pair in ids.windows(2) {
        app.tab.doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    (app, ids)
}

#[test]
fn edit_in_3d_follows_the_picked_bond_instead_of_the_previous_atom() {
    use crate::{app::Message, canvas::Edit};
    let (mut app, [a, b, c, oxygen]) = linked_chain();
    let drawing = app.tab.id;
    app.set_selection(vec![oxygen]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let linked = app.tab.id;
    app.select_tab(app.tab_index(drawing).unwrap());
    let _ = app.update(Message::Canvas(Edit::ContextMenu {
        position: iced::Point::new(120., 120.),
        at: Point::new(21., 0.),
        selected: vec![a, b],
        hit: vec![a, b],
    }));
    assert!(app.selected_bond().is_some());
    let edit = app.main_context_menu_action("Edit in 3D").unwrap();
    let _ = app.update(edit);
    assert_eq!(app.tab.id, linked);
    let s = app.tab.studio3d.as_ref().unwrap();
    let sources = s
        .selection
        .iter()
        .map(|&i| s.structure.atoms[i].source)
        .collect::<Vec<_>>();
    assert_eq!(sources, [Some(a), Some(b)]);
    let length = s
        .structure
        .measure_distance(s.selection[0], s.selection[1])
        .unwrap();
    assert_eq!(s.bond_length_input, format!("{length:.3}"));
    let _ = app.update(Message::Delete);
    let s = app.tab.studio3d.as_ref().unwrap();
    let left = s
        .structure
        .atoms
        .iter()
        .filter_map(|a| a.source)
        .collect::<Vec<_>>();
    assert_eq!(left, [c, oxygen]);
}

#[test]
fn missing_drawing_pick_clears_the_previous_studio_selection() {
    let (mut app, [a, b, _, oxygen]) = linked_chain();
    let drawing = app.tab.id;
    app.set_selection(vec![b]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let linked = app.tab.id;
    let _ = app.studio3d_action(Action::DeleteSelected);
    let s = app.tab.studio3d.as_ref().unwrap();
    let before = s.structure.clone();
    let last = s
        .structure
        .atoms
        .iter()
        .position(|x| x.source == Some(oxygen))
        .unwrap();
    for pick in [vec![b], vec![a, b]] {
        let _ = app.studio3d_action(Action::SelectAtomFromList(last));
        app.select_tab(app.tab_index(drawing).unwrap());
        app.set_selection(pick);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert_eq!(app.tab.id, linked);
        let s = app.tab.studio3d.as_ref().unwrap();
        assert!(s.selection.is_empty());
        assert!(s.status.contains("no longer"));
        let _ = app.studio3d_action(Action::DeleteSelected);
        assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, before);
    }
}

#[test]
fn edit_in_3d_distinguishes_a_picked_bond_from_a_whole_molecule() {
    use crate::{app::Message, canvas::Edit};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let _ = app.update(Message::Canvas(Edit::SelectBond(b, a, Point::new(21., 0.))));
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let s = app.tab.studio3d.as_ref().unwrap();
    let sources = s
        .selection
        .iter()
        .map(|&i| s.structure.atoms[i].source)
        .collect::<Vec<_>>();
    assert_eq!(sources, [Some(b), Some(a)]);
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    app.select_tab(app.tab_index(drawing).unwrap());
    app.set_selection(vec![a, b]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().selection, [0]);
}

#[test]
fn edit_in_3d_resumes_the_linked_session_before_and_after_send() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(30., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let _ = app.studio3d_action(Action::ToggleFreezeSelected);
    let history = app.tab.studio3d.as_ref().unwrap().undo_stack.len();
    assert!(history > 0);
    app.select_tab(app.tab_index(drawing).unwrap());
    app.set_selection(vec![b]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(app.tab.id, studio);
    let s = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(s.structure.atoms[s.selection[0]].source, Some(b));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.models.len(), 1);
    let _ = app.studio3d_action(Action::OpenLinkedModel(a));
    assert_eq!(app.tab.id, studio);
    let s = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(s.structure.frozen_count(), 1);
    assert_eq!(s.undo_stack.len(), history);
    assert_eq!(app.strip().count(), 2);
    app.select_tab(app.tab_index(drawing).unwrap());
    app.tab.doc.models[0].atoms[0].xyz[0] += 0.5;
    let _ = app.studio3d_action(Action::OpenLinkedModel(a));
    assert_ne!(app.tab.id, studio);
    assert_eq!(app.strip().count(), 3);
}

#[test]
fn studio_updates_keep_newer_drawing_appearance_and_send_explicit_changes() {
    use reshiki::models3d::{Look, Style};
    for rebuild in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let studio = app.tab.id;
        app.tab
            .studio3d
            .as_mut()
            .unwrap()
            .structure
            .add_atom("C", [0.; 3], None);
        let _ = app.studio3d_action(Action::SendTo2d);
        let model = &mut app.tab.doc.models[0];
        model.style = Style::Wireframe;
        model.look = Look::Glossy;
        model.rotation = [0., 1., 0., 0.];
        let before = model.clone();
        app.select_tab(app.tab_index(studio).unwrap());
        if rebuild {
            app.tab
                .studio3d
                .as_mut()
                .unwrap()
                .structure
                .attach_fragment(Some(0), super::super::structure::FragmentKind::Hydroxyl);
        }
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1);
        let sent = &app.tab.doc.models[0];
        assert_eq!(sent.style, before.style);
        assert_eq!(sent.look, before.look);
        assert_eq!(sent.rotation, before.rotation);
        app.select_tab(app.tab_index(studio).unwrap());
        let _ = app.studio3d_action(Action::SetRenderStyle(super::super::RenderStyle::Stick));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models[0].style, Style::Stick);
        assert_eq!(app.tab.doc.models[0].look, Look::Glossy);
        let _ = app.update(crate::app::Message::Undo);
        assert_eq!(app.tab.doc.models[0].style, Style::Wireframe);
    }
}

#[test]
fn first_studio_placement_undo_and_redo_restore_the_drawing_name() {
    use crate::app::Message;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let mut ethanol = Structure::preset(Preset::Ethanol);
    ethanol.name = "Ethanol".into();
    app.tab.studio3d.as_mut().unwrap().structure = ethanol;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.name(), "Ethanol");
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models.is_empty());
    assert_eq!(app.tab.name(), "Untitled");
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.name(), "Ethanol");
    assert_eq!(app.tab.doc.models.len(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.name(), "Untitled");

    // A different first placement must not inherit the undone one's name.
    let _ = app.studio3d_action(Action::OpenNewTab);
    let mut next = Structure::preset(Preset::Ethanol);
    next.name = "Second sample".into();
    app.tab.studio3d.as_mut().unwrap().structure = next;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.name(), "Second sample");
    assert!(!app.tab.history.can_redo());
}

#[test]
fn studio_placement_preserves_a_drawing_with_only_a_caption() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: app.tab.doc.next_id(),
        position: Point::default(),
        text: "Sample series".into(),
        format: Default::default(),
    });
    let _ = app.studio3d_action(Action::OpenNewTab);
    app.tab.studio3d.as_mut().unwrap().structure = Structure::preset(Preset::Ethanol);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.annotations.len(), 1);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.name(), "Untitled");
}

#[tokio::test]
async fn undo_in_drawing_changes_update_to_send_copy_until_redo() {
    use crate::app::{Message, drawing_polish_qa::Ui};
    let size = crate::MIN_DESKTOP_SIZE;
    let mut ui = Ui::with_backend(size, false, Some("tiny-skia")).await;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    let _ = app.update(Message::WindowSize(size));
    let drawing = app.tab.id;
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(30., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![a, b]);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let studio = app.tab.id;
    let update = "studio3d-update-2d-model";
    ui.activate(&mut app, update);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.models.len(), 1);
    app.select_tab(app.tab_index(studio).unwrap());
    assert!(ui.semantics(&app).nodes.iter().any(|n| n.id == update));
    app.select_tab(app.tab_index(drawing).unwrap());
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.models.is_empty());
    app.select_tab(app.tab_index(studio).unwrap());
    let tree = ui.semantics(&app);
    assert!(!tree.nodes.iter().any(|n| n.id == update));
    let copy = tree
        .nodes
        .iter()
        .find(|n| n.id == "studio3d-send-to-2d")
        .unwrap();
    assert!(copy.name.contains("separate copy") && copy.visible_bounds.is_some());
    if let Some(dir) = std::env::var_os("RESHIKI_STUDIO_TRANSFER_QA") {
        ui.capture(
            &app,
            Some(&std::path::PathBuf::from(dir).join("after-undo.png")),
        );
    }
    app.select_tab(app.tab_index(drawing).unwrap());
    let _ = app.update(Message::Redo);
    app.select_tab(app.tab_index(studio).unwrap());
    ui.activate(&mut app, update);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.models.len(), 1);
}

#[test]
fn edit_in_3d_uses_current_drawing_after_bond_element_and_attachment_edits() {
    for edit in ["double bond", "element", "attachment"] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let drawing = app.tab.id;
        let a = app.tab.doc.add_atom("C", Point::default());
        let b = app.tab.doc.add_atom("C", Point::new(30., 0.));
        app.tab.doc.add_bond(a, b, 1, "plain");
        app.set_selection(vec![a, b]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let old_studio = app.tab.id;
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models[0].hydrogens.len(), 6);
        let before = app.tab.doc.clone();
        reshiki::models3d::set_display(&mut app.tab.doc, 0, reshiki::models3d::Display::TwoD);
        let doc = &mut app.tab.doc;
        let hydrogens = match edit {
            "double bond" => {
                doc.bonds[0].order = 2;
                4
            }
            "element" => {
                doc.atom_mut(b).unwrap().element = "N".into();
                5
            }
            _ => {
                let c = doc.add_atom("O", Point::new(60., 0.));
                doc.add_bond(b, c, 1, "plain");
                6
            }
        };
        app.changed(before);
        let original = app.tab.doc.clone();
        assert!(original.models[0].is_stale(&original), "{edit}");
        app.set_selection(vec![a]);
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let fresh = app.tab.id;
        assert_ne!(fresh, old_studio);
        let s = &app.tab.studio3d.as_ref().unwrap().structure;
        assert_eq!(
            s.atoms.iter().filter(|atom| atom.element == "H").count(),
            hydrogens,
            "{edit}"
        );
        for atom in &original.atoms {
            assert!(
                s.atoms
                    .iter()
                    .any(|site| site.source == Some(atom.id) && site.element == atom.element),
                "{edit}"
            );
        }
        app.select_tab(app.tab_index(drawing).unwrap());
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        assert_eq!(app.tab.id, fresh, "{edit}");
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1, "{edit} {}", app.status);
        assert_eq!(app.tab.doc.models[0].hydrogens.len(), hydrogens);
        assert!(!app.tab.doc.models[0].is_stale(&app.tab.doc));
        assert_eq!(app.tab.doc.atoms.len(), original.atoms.len());
        let _ = app.update(crate::app::Message::Undo);
        assert_eq!(app.tab.doc, original);
    }
}
