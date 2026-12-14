use super::super::{Action, Preset, Studio, Tool, ViewportEvent, structure::CopiedGroupPlan};
use crate::app::{App, Message, tabs};
use reshiki::document::Point;
use std::sync::Arc;

fn studio(app: &App) -> &Studio {
    app.tab.studio3d.as_deref().unwrap()
}

fn act(app: &mut App, action: Action) {
    let _ = app.studio3d_action(action);
}

fn copy_side(app: &mut App, a: usize, b: usize) {
    for (index, additive) in [(a, false), (b, true)] {
        act(
            app,
            Action::Viewport(ViewportEvent::ClickAtom {
                index,
                additive,
                alt: false,
            }),
        );
    }
    assert_eq!(studio(app).selection, [a, b]);
    act(app, Action::CopyGroup);
}

fn copy_hydroxymethyl(app: &mut App) {
    act(app, Action::OpenNewTab);
    act(app, Action::LoadPreset(Preset::Ethanol));
    // CH₃ → CH₂OH in the preset's atom order.
    copy_side(app, 0, 1);
    assert_eq!(studio(app).tool, Tool::Select);
    assert!(studio(app).selection.is_empty());
    assert!(!studio(app).is_dirty());
}

fn preview(app: &App, target: usize) -> Arc<CopiedGroupPlan> {
    app.studio_group
        .as_ref()
        .unwrap()
        .preview(studio(app), target)
        .unwrap()
}

fn attach(app: &App, target: usize) -> Action {
    Action::AttachCopiedGroup {
        owner: studio(app).image_owner,
        target,
        group: app.studio_group.as_ref().unwrap().group.clone(),
    }
}

#[test]
fn copied_group_survives_an_invalid_cut_and_rechecks_the_active_studio_and_site() {
    let (mut app, _) = App::new();
    copy_hydroxymethyl(&mut app);
    let group = app.studio_group.as_ref().unwrap().group.clone();
    copy_side(&mut app, 0, 2); // The carbon and oxygen are not neighbors.
    assert!(studio(&app).status.contains("single bond"));
    act(&mut app, Action::SetActiveElement("F".into()));
    act(&mut app, Action::SetTool(Tool::Select));
    assert!(Arc::ptr_eq(
        &group,
        &app.studio_group.as_ref().unwrap().group
    ));
    act(&mut app, Action::SelectAtomFromList(3));
    let source_action = attach(&app, 3);
    let source_preview = preview(&app, 3);

    // Two tabs can have the same geometry revision and selected atom index.
    act(&mut app, Action::OpenNewTab);
    act(&mut app, Action::LoadPreset(Preset::Ethanol));
    act(&mut app, Action::SelectAtomFromList(3));
    let original = studio(&app).structure.clone();
    let revision = app.tab.revision;
    let plan = preview(&app, 3);
    assert!(!Arc::ptr_eq(&source_preview, &plan));
    act(
        &mut app,
        Action::Viewport(ViewportEvent::Orbit(9., -6., false)),
    );
    assert!(Arc::ptr_eq(&plan, &preview(&app, 3)));
    act(&mut app, source_action);
    let old_pick = attach(&app, 3);
    act(&mut app, Action::SelectAtomFromList(4));
    act(&mut app, old_pick);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(studio(&app).structure, original);
    let next = preview(&app, 4);
    assert_ne!(next.positions, plan.positions);

    let current = attach(&app, 4);
    act(&mut app, current);
    let s = studio(&app);
    assert_eq!(s.structure.atoms[s.selection[0]].xyz, next.positions[0]);
    // The following H now occupies slot 4.
    assert!(!Arc::ptr_eq(&next, &preview(&app, 4)));
    act(&mut app, Action::ClearCopiedGroup);
    assert!(app.studio_group.is_none());
    act(&mut app, Action::Undo);
    assert_eq!(studio(&app).structure, original);
    assert!(app.studio_group.is_none());
}

#[test]
fn copied_branch_from_a_closed_tab_updates_one_linked_methyl_through_history() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let doc = &mut app.tab.doc;
    let at = Point::new(0., doc.drawing_style.bond_length_world);
    let scaffold = doc.add_atom("C", Point::default());
    let methyl = doc.add_atom("C", at);
    doc.add_bond(scaffold, methyl, 1, "plain");
    let carbon = doc.atom_mut(methyl).unwrap();
    carbon.no_implicit = true;
    carbon.explicit_h = 3;
    carbon.label_h = 3;
    app.set_selection(vec![methyl]);
    act(&mut app, Action::OpenLinkedFromSelection);
    let destination = app.tab.id;
    let target = studio(&app).selection[0];
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);

    copy_hydroxymethyl(&mut app);
    let donor = app.tab.id;
    let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
    assert!(app.tab_index(donor).is_none());
    app.select_tab(app.tab_index(destination).unwrap());
    let plan = preview(&app, target);
    let apply = attach(&app, target);
    act(&mut app, apply);
    let s = studio(&app);
    let root = s.selection[0];
    assert_eq!(s.structure.atoms[root].source, Some(methyl));
    assert_eq!(s.structure.atoms[root].xyz, plan.positions[0]);
    assert!(app.studio_group.as_ref().unwrap().preview(s, root).is_err());

    for step in [None, Some(Action::Undo), Some(Action::Redo)] {
        app.select_tab(app.tab_index(destination).unwrap());
        let original = matches!(step, Some(Action::Undo));
        if let Some(action) = step {
            act(&mut app, action);
        }
        if original {
            assert_eq!(preview(&app, target).positions, plan.positions);
        }
        act(&mut app, Action::SendTo2d);
        assert_eq!(app.tab.id, drawing);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        let model = &doc.models[0];
        assert!(!model.is_stale(doc));
        assert!(doc.bond_between(scaffold, methyl).is_some());
        assert_eq!(doc.atom(scaffold).unwrap().position, Point::default());
        let site = doc.atom(methyl).unwrap();
        assert_eq!(site.position, at);
        assert_eq!(site.explicit_h, if original { 3 } else { 2 });
        let oxygen = doc.atoms.iter().find(|a| a.element == "O");
        assert_eq!(oxygen.is_some(), !original);
        if let Some(o) = oxygen {
            assert!(doc.bond_between(methyl, o.id).is_some());
            let slots = model.frame_sources();
            for (i, id) in [methyl, o.id].into_iter().enumerate() {
                let k = slots.iter().position(|&source| source == Some(id)).unwrap();
                assert_eq!(
                    model.frame_positions()[k],
                    plan.positions[i].map(|x| x as f32)
                );
            }
        }
    }
}

#[test]
fn flat_wedges_must_be_resolved_before_copying_the_marked_side() {
    for (f, cl) in [("wedge", "hash"), ("hash", "wedge")] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let center = doc.add_atom("C", Point::default());
        for (element, display, x, y) in [
            ("F", f, -18., -32.),
            ("Cl", cl, 18., -32.),
            ("Br", "plain", -31., 18.),
            ("C", "plain", 31., 18.),
        ] {
            let id = doc.add_atom(element, Point::new(x, y));
            doc.add_bond(center, id, 1, display);
        }
        app.set_selection(vec![center]);
        act(&mut app, Action::OpenLinkedFromSelection);
        copy_side(&mut app, 4, 0);
        assert!(app.studio_group.is_none());
        assert!(studio(&app).status.contains("Generate a 3D model"));
        assert!(!studio(&app).is_dirty());
        // The reverse direction leaves the marked carbon behind.
        act(&mut app, Action::ReverseSelection);
        act(&mut app, Action::CopyGroup);
        assert_eq!(
            app.studio_group
                .as_ref()
                .unwrap()
                .group
                .structure
                .atoms
                .len(),
            4
        );
    }
}

#[test]
fn copied_alkenes_keep_their_isomer_and_normal_bond_lengths_through_history() {
    use super::super::Structure;
    use reshiki::document::Document;

    for (cis, branched) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let donor = &mut app.tab.doc;
        let last = if cis { (0., 52.) } else { (45., 26.) };
        let [a, b, c, d] = [(-30., 0.), (0., 0.), (15., 26.), last]
            .map(|(x, y)| donor.add_atom("C", Point::new(x, y)));
        donor.add_bond(a, b, 1, "plain");
        donor.add_bond(b, c, 2, "plain");
        donor.add_bond(c, d, 1, "plain");
        if branched {
            // This extra substituent needs a reference on the original
            // scaffold side. Reversing the two arms can flip the alkene.
            let f = donor.add_atom("F", Point::new(15., -26.));
            let other = if cis { (45., 26.) } else { (0., 52.) };
            let cl = donor.add_atom("Cl", Point::new(other.0, other.1));
            donor.add_bond(b, f, 1, "plain");
            donor.add_bond(c, cl, 1, "plain");
        }
        app.set_selection(vec![a]);
        act(&mut app, Action::OpenLinkedFromSelection);
        copy_side(&mut app, 0, 1);
        app.add_tab();
        let dest = &mut app.tab.doc;
        let length = dest.drawing_style.bond_length_world;
        let a = dest.add_atom("C", Point::default());
        let b = dest.add_atom("C", Point::new(length, 0.));
        dest.add_bond(a, b, 1, "plain");
        app.set_selection(vec![b]);
        act(&mut app, Action::OpenLinkedFromSelection);
        let tab = app.tab.id;
        let edit = attach(&app, studio(&app).selection[0]);
        act(&mut app, edit);
        let xyz = studio(&app)
            .structure
            .atoms
            .iter()
            .map(|a| a.xyz.map(|x| x as f32))
            .collect::<Vec<_>>();
        for action in [None, Some(Action::Undo), Some(Action::Redo)] {
            app.select_tab(app.tab_index(tab).unwrap());
            let reverted = matches!(action, Some(Action::Undo));
            if let Some(action) = action {
                act(&mut app, action);
            }
            act(&mut app, Action::SendTo2d);
            let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
            assert_eq!(saved.models.len(), 1, "{}", app.status);
            if reverted {
                assert_eq!(saved.atoms.len(), 2);
                assert_eq!(saved.bonds[0].order, 1);
                continue;
            }
            let p = saved.atoms.iter().map(|a| a.position).collect::<Vec<_>>();
            assert_eq!(p.len(), if branched { 6 } else { 4 });
            for bond in &saved.bonds {
                let ab = saved
                    .atom(bond.a)
                    .unwrap()
                    .position
                    .distance(saved.atom(bond.b).unwrap().position);
                assert!((ab - length).abs() < 0.001, "{ab} for {bond:?}");
            }
            let side =
                |q: Point| (p[2].x - p[1].x) * (q.y - p[1].y) - (p[2].y - p[1].y) * (q.x - p[1].x);
            assert_eq!(side(p[0]) * side(p[3]) > 0., cis);
            let restored = Structure::from_document_model(&saved, 0).unwrap();
            let frame = restored.to_qc_frame(0, 1).unwrap();
            assert!(
                reshiki::science::stereo_changes_strict(&saved, &frame.drawing_atoms, &frame)
                    .unwrap()
                    .is_empty()
            );
            let points = saved.models[0].frame_positions();
            assert_eq!(xyz.len(), points.len());
            assert!(xyz.iter().all(|p| points.contains(p)));
        }
    }
}

#[test]
fn copied_isotope_at_attachment_point_keeps_one_linked_model() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    app.set_selection(vec![b]);
    act(&mut app, Action::OpenLinkedFromSelection);
    let tab = app.tab.id;
    let target = studio(&app).selection[0];
    act(&mut app, Action::OpenNewTab);
    let donor = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let c = donor.add_atom("C", [-1.5, 0., 0.], None);
    let n = donor.add_atom("N", [0.; 3], Some(c));
    let o = donor.add_atom("O", [0.6, 1.1, 0.], Some(n));
    let anion = donor.add_atom("O", [0.6, -1.1, 0.], Some(n));
    donor.set_bond_order(n, o, 2);
    donor.atoms[n].charge = 1;
    donor.atoms[n].isotope = Some(15);
    donor.atoms[anion].charge = -1;
    copy_side(&mut app, c, n);
    app.select_tab(app.tab_index(tab).unwrap());
    let edit = attach(&app, target);
    act(&mut app, edit);
    for step in [None, Some(Action::Undo), Some(Action::Redo)] {
        app.select_tab(app.tab_index(tab).unwrap());
        let reverted = matches!(step, Some(Action::Undo));
        if let Some(action) = step {
            act(&mut app, action);
        }
        act(&mut app, Action::SendTo2d);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{}", app.status);
        assert_eq!(doc.atoms.len(), if reverted { 2 } else { 4 });
        let root = doc.atom(b).unwrap();
        assert_eq!(
            (root.element.as_str(), root.isotope, root.charge),
            if reverted { ("C", 0, 0) } else { ("N", 15, 1) }
        );
        assert!(doc.bond_between(a, b).is_some());
    }
}

// A linked 2-butanol model with an unspecified stereocenter next to the
// target methyl. Stage a CH(F)Cl replacement from a second Studio tab.
fn staged_stereo_copy(flat: bool) -> (App, crate::app::document_tab::TabId, u64, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    let d = &mut app.tab.doc;
    let alcohol = d.add_atom("C", Point::default());
    let methyl = d.add_atom("C", Point::new(42., 0.));
    let oxygen = d.add_atom("O", Point::new(-21., -36.4));
    let methylene = d.add_atom("C", Point::new(-21., 36.4));
    let end = d.add_atom("C", Point::new(-63., 36.4));
    for id in [methyl, oxygen, methylene] {
        d.add_bond(alcohol, id, 1, "plain");
    }
    d.add_bond(methylene, end, 1, "plain");
    app.set_selection(vec![methyl]);
    act(&mut app, Action::OpenLinkedFromSelection);
    let destination = app.tab.id;
    let target = studio(&app).selection[0];
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);

    act(&mut app, Action::OpenNewTab);
    let donor = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let [stem, f, cl, h] = if flat {
        // Invalid planar tetrahedral carbon, as in an unrelaxed XYZ import.
        [
            [-1.5, 0., 0.],
            [0., 1.35, 0.],
            [1.76, 0., 0.],
            [0., -1.09, 0.],
        ]
    } else {
        [
            [-0.88, -0.88, 0.88],
            [0.78, 0.78, 0.78],
            [1.02, -1.02, -1.02],
            [-0.63, 0.63, -0.63],
        ]
    };
    donor.add_atom("C", stem, None);
    donor.add_atom("C", [0.; 3], Some(0));
    for (symbol, xyz) in [("F", f), ("Cl", cl), ("H", h)] {
        donor.add_atom(symbol, xyz, Some(1));
    }
    assert_eq!(donor.add_hydrogens(), 3);
    copy_side(&mut app, 0, 1);
    app.select_tab(app.tab_index(destination).unwrap());
    let edit = attach(&app, target);
    act(&mut app, edit);
    assert!(studio(&app).can_undo());
    (app, drawing, alcohol, methyl)
}

#[test]
fn copied_wedge_survives_repeat_update_without_assigning_the_adjacent_alcohol() {
    use super::super::Structure;
    use reshiki::{
        document::Document,
        science::{stereo_changes_strict, tetrahedral_stereo},
    };
    let (mut app, drawing, alcohol, methyl) = staged_stereo_copy(false);
    let destination = app.tab.id;
    let mut first_mark = None;
    for step in ["attach", "turn", "undo", "redo"] {
        app.select_tab(app.tab_index(destination).unwrap());
        match step {
            "turn" => act(
                &mut app,
                Action::Viewport(ViewportEvent::Orbit(35., -12., false)),
            ),
            "undo" => act(&mut app, Action::Undo),
            "redo" => act(&mut app, Action::Redo),
            _ => {}
        }
        act(&mut app, Action::SendTo2d);
        assert_eq!(app.tab.id, drawing, "{step}: {}", app.status);
        let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(saved.models.len(), 1, "{step}: {}", app.status);
        assert!(!saved.models[0].is_stale(&saved));
        let marks: Vec<_> = saved
            .bonds
            .iter()
            .filter(|b| b.specifies_stereo())
            .collect();
        if step == "undo" {
            assert!(marks.is_empty());
            assert_eq!(saved.atoms.len(), 5);
            continue;
        }
        assert_eq!(marks.len(), 1);
        let mark = marks[0];
        assert_eq!(mark.a, methyl);
        assert!(matches!(mark.display.as_str(), "wedge" | "hash"));
        if step == "attach" {
            first_mark = Some((mark.b, mark.display.clone()));
        } else if step == "turn" {
            assert_eq!(first_mark, Some((mark.b, mark.display.clone())));
        }
        let restored = Structure::from_document_model(&saved, 0).unwrap();
        let frame = restored.to_qc_frame(0, 1).unwrap();
        let ids: Vec<_> = saved.atoms.iter().map(|a| a.id).collect();
        let stereo =
            tetrahedral_stereo(&saved, &ids, Some((&frame.drawing_atoms, &frame))).unwrap();
        assert!(stereo.has_defined);
        assert!(
            stereo
                .undefined
                .iter()
                .any(|site| site.atom == alcohol && site.winding.is_some())
        );
        assert!(
            stereo_changes_strict(&saved, &frame.drawing_atoms, &frame)
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn undo_of_copied_group_preserves_an_equivalent_user_redrawn_wedge() {
    let (mut app, drawing, _, methyl) = staged_stereo_copy(false);
    let destination = app.tab.id;
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    let before = app.tab.doc.clone();
    let chemistry = before.models[0].source_chemistry(&before);
    let d = &mut app.tab.doc;
    let original = d
        .bonds
        .iter_mut()
        .find(|b| b.a == methyl && b.specifies_stereo())
        .unwrap();
    let old = original.b;
    original.display = "plain".into();
    // Move the wedge to the other halogen without changing the configuration.
    let other = d
        .atoms
        .iter()
        .find(|a| matches!(a.element.as_str(), "F" | "Cl") && a.id != old)
        .unwrap()
        .id;
    let (i, _) = d.bond_between(methyl, other).unwrap();
    if d.bonds[i].a != methyl {
        d.bonds[i].reverse();
    }
    d.bonds[i].display = "wedge".into();
    if d.models[0].source_chemistry(d) != chemistry {
        d.bonds[i].display = "hash".into();
    }
    app.changed(before);
    let d = &app.tab.doc;
    assert_eq!(d.models[0].source_chemistry(d), chemistry);
    assert!(!d.models[0].is_stale(d));
    let user_mark = d.bond_between(methyl, other).unwrap().1.clone();
    assert!(user_mark.specifies_stereo());

    app.select_tab(app.tab_index(destination).unwrap());
    act(&mut app, Action::Undo);
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    let d = &app.tab.doc;
    assert_eq!(d.models.len(), 2, "{}", app.status);
    assert_eq!(d.bond_between(methyl, other).unwrap().1, &user_mark);
    assert_eq!(d.bond_between(methyl, old).unwrap().1.display, "plain");
    assert_eq!(d.models[0].source_chemistry(d), chemistry);
}

#[test]
fn ambiguous_copied_geometry_rolls_back_the_drawing_and_keeps_studio_selected() {
    let (mut app, drawing, _, _) = staged_stereo_copy(true);
    let destination = app.tab.id;
    let tab = app.strip().find(|t| t.id == drawing).unwrap();
    let before = tab.doc.clone();
    let revision = tab.revision;
    let selected = studio(&app).selection.clone();
    let attached = studio(&app).structure.clone();
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, destination, "{}", app.status);
    assert!(
        app.error && app.status.contains("ambiguous"),
        "{}",
        app.status
    );
    assert_eq!(studio(&app).selection, selected);
    assert_eq!(studio(&app).structure, attached);
    assert!(studio(&app).can_undo());
    let tab = app.strip().find(|t| t.id == drawing).unwrap();
    assert_eq!(tab.revision, revision);
    assert_eq!(tab.doc, before);
}

#[test]
fn undo_chiral_replacement_of_an_already_copied_methyl_after_studio_reload() {
    use super::super::StudioDocument;
    // Ethanol's O3 → C2 side is ethyl. Replace C1 to obtain 1-propanol.
    let (mut app, _) = App::new();
    app.tab.busy = false;
    act(&mut app, Action::OpenNewTab);
    act(&mut app, Action::LoadPreset(Preset::Ethanol));
    copy_side(&mut app, 2, 1);
    act(&mut app, Action::SelectAtomFromList(0));
    let edit = attach(&app, 0);
    act(&mut app, edit);
    let methyl = studio(&app).selection[0] + 1;
    assert_eq!(studio(&app).structure.formula_unicode(), "C₃H₈O");
    let json = StudioDocument::from_studio(studio(&app))
        .to_json_pretty()
        .unwrap();

    // A separate window has no clipboard or link to the previous drawing.
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.id;
    app.open_studio3d_from_file("copied-propanol.rsk3d.json".into(), json);
    let destination = app.tab.id;
    assert!(studio(&app).structure.atoms[methyl].copy_edit().is_some());
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.models.len(), 1);

    act(&mut app, Action::OpenNewTab);
    let donor = &mut app.tab.studio3d.as_mut().unwrap().structure;
    donor.add_atom("C", [-0.88, -0.88, 0.88], None);
    donor.add_atom("C", [0.; 3], Some(0));
    donor.add_atom("F", [0.78, 0.78, 0.78], Some(1));
    donor.add_atom("Cl", [1.02, -1.02, -1.02], Some(1));
    donor.add_atom("H", [-0.63, 0.63, -0.63], Some(1));
    donor.add_hydrogens();
    copy_side(&mut app, 0, 1);
    app.select_tab(app.tab_index(destination).unwrap());
    let site = studio(&app).structure.atoms[methyl].source.unwrap();
    act(&mut app, Action::SelectAtomFromList(methyl));
    let edit = attach(&app, methyl);
    act(&mut app, edit);
    for step in ["attach", "undo", "redo"] {
        app.select_tab(app.tab_index(destination).unwrap());
        match step {
            "undo" => act(&mut app, Action::Undo),
            "redo" => act(&mut app, Action::Redo),
            _ => {}
        }
        act(&mut app, Action::SendTo2d);
        assert_eq!(app.tab.id, drawing, "{step}: {}", app.status);
        let doc = &app.tab.doc;
        assert_eq!(doc.models.len(), 1, "{step}: {}", app.status);
        assert!(!doc.models[0].is_stale(doc));
        assert_eq!(doc.atoms.len(), if step == "undo" { 4 } else { 6 });
        assert_eq!(
            doc.bonds
                .iter()
                .any(|b| b.a == site && b.specifies_stereo()),
            step != "undo"
        );
    }
}

fn lifted_haloethane() -> (App, u64) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let d = &mut app.tab.doc;
    let center = d.add_atom("C", Point::default());
    for (symbol, x, y) in [("C", 42., 0.), ("F", -21., 36.4), ("Cl", -21., -36.4)] {
        let id = d.add_atom(symbol, Point::new(x, y));
        d.add_bond(center, id, 1, "plain");
    }
    app.set_selection(vec![center]);
    act(&mut app, Action::OpenLinkedFromSelection);
    (app, center)
}

fn replace_terminal_methyl(app: &mut App, chain_len: usize) -> (u64, u64) {
    app.add_tab();
    let destination = app.tab.id;
    let d = &mut app.tab.doc;
    let a = d.add_atom("C", Point::default());
    let b = d.add_atom("C", Point::new(42., 0.));
    d.add_bond(a, b, 1, "plain");
    if chain_len == 3 {
        let tail = d.add_atom("C", Point::new(-21., 36.4));
        d.add_bond(a, tail, 1, "plain");
    }
    app.set_selection(vec![b]);
    act(app, Action::OpenLinkedFromSelection);
    let edit = attach(app, studio(app).selection[0]);
    act(app, edit);
    act(app, Action::SendTo2d);
    assert_eq!(app.tab.id, destination, "{}", app.status);
    (a, b)
}

#[test]
fn reopening_an_unassigned_drawing_model_must_not_invent_a_copied_stereocenter() {
    use reshiki::document::Document;
    for reopen in [false, true] {
        let (mut app, center) = lifted_haloethane();
        if reopen {
            // No optimisation or geometry edits. Only the lift's seed depths exist.
            act(&mut app, Action::SendTo2d);
            let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
            assert_eq!(saved.models.len(), 1);
            assert!(saved.bonds.iter().all(|b| !b.specifies_stereo()));
            let (mut fresh, _) = App::new();
            fresh.tab.busy = false;
            fresh.tab.doc = saved;
            app = fresh;
            act(&mut app, Action::OpenLinkedModel(center));
        }
        assert_eq!(studio(&app).structure.atoms[0].source, Some(center));
        copy_side(&mut app, 1, 0);
        let (_, b) = replace_terminal_methyl(&mut app, 2);
        let d = &app.tab.doc;
        assert_eq!(d.models.len(), 1);
        assert_eq!(d.atoms.len(), 4);
        assert!(d.atom(b).unwrap().stereo.is_none());
        assert!(
            d.bonds.iter().all(|bond| !bond.specifies_stereo()),
            "reopen={reopen}: {:?}",
            d.bonds
        );
    }
}

#[test]
fn fit_includes_a_visible_group_without_changing_the_edit_or_the_default_view() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    act(&mut app, Action::OpenNewTab);
    let chain = &mut app.tab.studio3d.as_mut().unwrap().structure;
    for i in 0_usize..9 {
        chain.add_atom(
            "C",
            [i as f64 * 1.33, (i % 2) as f64 * 0.77, 0.],
            i.checked_sub(1),
        );
    }
    chain.add_hydrogens();
    copy_side(&mut app, 0, 1);
    app.add_tab();
    let d = &mut app.tab.doc;
    let a = d.add_atom("C", Point::default());
    let b = d.add_atom("C", Point::new(42., 0.));
    d.add_bond(a, b, 1, "plain");
    app.set_selection(vec![b]);
    act(&mut app, Action::OpenLinkedFromSelection);
    act(
        &mut app,
        Action::SelectPage(super::super::InspectorPage::Build),
    );
    let current = app.tab.studio3d.as_mut().unwrap();
    current.viewport_size = iced::Size::new(596., 512.);
    let preview_before = preview(&app, studio(&app).selection[0]);
    assert_eq!(studio(&app).camera.zoom, 1.);
    let _ = app.update(Message::Fit);
    let fitted = studio(&app).camera;
    assert!(fitted.preview_fit.is_some());
    let _ = app.update(Message::Fit);
    assert_eq!(studio(&app).camera, fitted);
    assert!(Arc::ptr_eq(
        &preview_before,
        &preview(&app, studio(&app).selection[0])
    ));
    app.inspector_open = false;
    let _ = app.update(Message::Fit);
    assert_eq!(studio(&app).camera.zoom, 1.);
    assert_eq!(studio(&app).camera.preview_fit, None);
    assert!(!studio(&app).is_dirty() && !studio(&app).can_undo());
}
fn haloethane_conformer(mut s: super::super::Structure, mirror: f64) -> reshiki::qcdata::Frame {
    let graph = s.adjacency();
    let mut tail = [
        [-1.89, -1.03, 0.],
        [-1.89, 0.51, 0.89],
        [-1.89, 0.51, -0.89],
    ]
    .into_iter();
    for (i, atom) in s.atoms.iter_mut().enumerate() {
        atom.xyz = match (i, atom.element.as_str()) {
            (0, "C") => [0.; 3],
            (1, "C") => [-1.53, 0., 0.],
            (_, "F") => [0.45, 1.27, 0.],
            (_, "Cl") => [0.59, -0.83, 1.44 * mirror],
            (_, "H") if graph[i] == [0] => [0.36, -0.51, -0.89 * mirror],
            (_, "H") => tail.next().unwrap(),
            _ => unreachable!(),
        };
    }
    s.to_qc_frame(0, 1).unwrap()
}

fn assert_marked_ethane_copy(mut app: App) {
    use super::super::Structure;
    use reshiki::science::stereo_changes_strict;
    let (_, b) = replace_terminal_methyl(&mut app, 2);
    let doc = &app.tab.doc;
    let model = Structure::from_document_model(doc, 0)
        .unwrap()
        .to_qc_frame(0, 1)
        .unwrap();
    let ink = doc
        .bonds
        .iter()
        .any(|bond| bond.a == b && bond.specifies_stereo());
    assert!(
        stereo_changes_strict(doc, &model.drawing_atoms, &model)
            .unwrap()
            .is_empty()
    );
    assert!(ink, "No wedge on the copied center");
}

#[test]
fn copied_conformers_keep_their_handedness_and_restoring_the_input_does_not_assign_it() {
    use super::super::Structure;
    use reshiki::{
        document::Document,
        science::{move_model, tetrahedral_stereo},
    };

    let mut handedness = Vec::new();
    for mirror in [-1., 1.] {
        let (mut app, center) = lifted_haloethane();
        act(&mut app, Action::SendTo2d);
        let before = app.tab.doc.clone();
        assert_eq!(before.models[0].drawing_seeds, vec![true; 4]);

        // Apply a resolved CH₃–CH(F)Cl conformer using the same operation
        // as xtb_use_step. Every H remains nearest to its original parent.
        let s = Structure::from_document_model(&before, 0).unwrap();
        let input = s.to_qc_frame(0, 1).unwrap();
        // An unchanged input or a translated copy of the drawing does not
        // resolve the center. A later real frame must still be recognized.
        let mut offset = input.clone();
        for xyz in &mut offset.positions_angstrom {
            xyz[2] += 3.;
        }
        let mut trial = before.clone();
        move_model(&mut trial, &input.drawing_atoms, &input).unwrap();
        assert_eq!(trial, before);
        move_model(&mut trial, &offset.drawing_atoms, &offset).unwrap();
        let translated = Structure::from_document_model(&trial, 0).unwrap();
        assert!(translated.copy_group([1, 0]).unwrap().structure.atoms[0].drawing_seed());
        let frame = haloethane_conformer(s, mirror);
        move_model(&mut app.tab.doc, &frame.drawing_atoms, &frame).unwrap();
        app.changed(before.clone());
        assert!(!app.error, "{}", app.status);
        let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        let restored = Structure::from_document_model(&saved, 0)
            .unwrap()
            .to_qc_frame(0, 1)
            .unwrap();
        let ids: Vec<_> = saved.atoms.iter().map(|a| a.id).collect();
        let xyz =
            tetrahedral_stereo(&saved, &ids, Some((&restored.drawing_atoms, &restored))).unwrap();
        let cip = xyz
            .undefined
            .iter()
            .find(|c| c.atom == center)
            .unwrap()
            .cip
            .clone()
            .unwrap();
        let mut original = saved.clone();
        move_model(&mut original, &input.drawing_atoms, &input).unwrap();
        assert_eq!(original.models[0], before.models[0]);
        let flat = Structure::from_document_model(&original, 0).unwrap();
        let root = &flat.copy_group([1, 0]).unwrap().structure.atoms[0];
        assert!(root.drawing_seed());
        handedness.push(cip);
        app.tab.doc = saved;
        act(&mut app, Action::OpenLinkedModel(center));
        copy_side(&mut app, 1, 0);
        assert_marked_ethane_copy(app);
    }
    assert_ne!(handedness[0], handedness[1]);
}

#[test]
fn copied_conformer_keeps_its_handedness_after_a_linked_substitution() {
    use super::super::{FragmentKind, Structure};
    use reshiki::{document::Document, science::move_model};
    for replace_methyl in [false, true] {
        let (mut app, center) = lifted_haloethane();
        let methyl = studio(&app).structure.atoms[1].source.unwrap();
        act(&mut app, Action::SendTo2d);
        let drawing = app.tab.id;
        let before = app.tab.doc.clone();
        let frame = haloethane_conformer(Structure::from_document_model(&before, 0).unwrap(), 1.);
        move_model(&mut app.tab.doc, &frame.drawing_atoms, &frame).unwrap();
        app.changed(before);
        act(&mut app, Action::OpenLinkedModel(center));
        // Edit a remote H, or replace the entire ligand so the center
        // retains just two of its original drawn neighbors.
        let s = &studio(&app).structure;
        let target = if replace_methyl {
            1
        } else {
            s.adjacency()[1]
                .iter()
                .copied()
                .find(|&j| s.atoms[j].element == "H")
                .unwrap()
        };
        act(&mut app, Action::SelectAtomFromList(target));
        act(&mut app, Action::SelectFragmentKind(FragmentKind::Hydroxyl));
        act(&mut app, Action::AttachActiveFragmentToSelected);
        act(&mut app, Action::SendTo2d);
        assert_eq!(app.tab.id, drawing, "{}", app.status);
        app.tab.doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(app.tab.doc.models.len(), 1);
        assert_eq!(app.tab.doc.atoms.len(), if replace_methyl { 4 } else { 5 });
        act(&mut app, Action::OpenLinkedModel(center));
        copy_drawing_bond(&mut app, methyl, center);
        assert_marked_ethane_copy(app);
    }
}

fn copy_drawing_bond(app: &mut App, parent: u64, center: u64) {
    let [a, b] = [parent, center].map(|id| {
        studio(app)
            .structure
            .atoms
            .iter()
            .position(|a| a.source == Some(id))
            .unwrap()
    });
    copy_side(app, a, b);
}

#[test]
fn copying_through_a_generated_methylene_h_does_not_invent_a_stereocenter() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let d = &mut app.tab.doc;
    let c = d.add_atom("C", Point::default());
    let a = d.add_atom("C", Point::new(42., 0.));
    let oxygen = d.add_atom("O", Point::new(-21., 36.4));
    d.add_bond(c, a, 1, "plain");
    d.add_bond(c, oxygen, 1, "plain");
    app.set_selection(vec![c]);
    act(&mut app, Action::OpenLinkedFromSelection);
    let s = &studio(&app).structure;
    let hydrogens = s.adjacency()[0]
        .iter()
        .copied()
        .filter(|&i| s.atoms[i].element == "H")
        .collect::<Vec<_>>();
    assert_eq!(hydrogens.len(), 2);
    let donor = app.tab.id;
    for h in hydrogens {
        use super::super::Structure;
        use reshiki::{document::Document, science::move_model};
        app.select_tab(app.tab_index(donor).unwrap());
        copy_side(&mut app, h, 0);
        // Replacing this H supplies a third drawn neighbor. A new
        // coordinate system still cannot assign the resulting 2-butanol.
        let (parent, center) = replace_terminal_methyl(&mut app, 3);
        let before = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        assert!(before.bonds.iter().all(|b| !b.specifies_stereo()));
        let mut rigid = Structure::from_document_model(&before, 0)
            .unwrap()
            .to_qc_frame(0, 1)
            .unwrap();
        for [x, y, z] in &mut rigid.positions_angstrom {
            (*x, *y) = (-*y + 6., *x - 3.);
            *z += 4.;
        }
        move_model(&mut app.tab.doc, &rigid.drawing_atoms, &rigid).unwrap();
        app.changed(before);
        act(&mut app, Action::ClearCopiedGroup);
        act(&mut app, Action::OpenLinkedModel(center));
        copy_drawing_bond(&mut app, parent, center);
        replace_terminal_methyl(&mut app, 3);
        assert!(app.tab.doc.bonds.iter().all(|b| !b.specifies_stereo()));
    }
}

#[test]
fn copied_substitution_undo_keeps_applied_and_step_zero_stereo_distinct() {
    use super::super::Structure;
    use reshiki::{document::Document, science::move_model};

    for (replace_methyl, mirror) in [(false, 1.), (true, -1.)] {
        let (mut app, center) = lifted_haloethane();
        let methyl = studio(&app).structure.atoms[1].source.unwrap();
        act(&mut app, Action::SendTo2d);
        let drawing = app.tab.id;
        let before = app.tab.doc.clone();
        let s = Structure::from_document_model(&before, 0).unwrap();
        let input = s.to_qc_frame(0, 1).unwrap();
        let frame = haloethane_conformer(s, mirror);
        move_model(&mut app.tab.doc, &frame.drawing_atoms, &frame).unwrap();
        app.changed(before.clone());
        app.tab.doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        let applied = app.tab.doc.models[0].clone();
        act(&mut app, Action::OpenLinkedModel(center));
        let tab = app.tab.id;

        // Take just the hydroxyl from ethanol in a separate Studio tab.
        act(&mut app, Action::OpenNewTab);
        act(&mut app, Action::LoadPreset(Preset::Ethanol));
        copy_side(&mut app, 1, 2);
        app.select_tab(app.tab_index(tab).unwrap());
        let s = &studio(&app).structure;
        let target = if replace_methyl {
            1
        } else {
            s.adjacency()[1]
                .iter()
                .copied()
                .find(|&j| s.atoms[j].element == "H")
                .unwrap()
        };
        act(&mut app, Action::SelectAtomFromList(target));
        let edit = attach(&app, target);
        act(&mut app, edit);
        for action in [
            None,
            Some(Action::Undo),
            Some(Action::Redo),
            Some(Action::Undo),
        ] {
            let restored = matches!(action, Some(Action::Undo));
            app.select_tab(app.tab_index(tab).unwrap());
            if let Some(action) = action {
                act(&mut app, action);
            }
            act(&mut app, Action::SendTo2d);
            assert_eq!(app.tab.id, drawing, "{}", app.status);
            let doc = &app.tab.doc;
            assert_eq!(doc.models.len(), 1);
            assert_eq!(doc.atoms.iter().any(|a| a.element == "O"), !restored);
            let s = Structure::from_document_model(doc, 0).unwrap();
            let [a, b] = [methyl, center]
                .map(|id| s.atoms.iter().position(|a| a.source == Some(id)).unwrap());
            assert!(
                !s.copy_group([a, b]).unwrap().structure.atoms[0].drawing_seed(),
                "lost active conformer"
            );
        }

        let restored = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        assert_eq!(
            restored.models[0].frame_positions(),
            applied.frame_positions()
        );
        assert_eq!(restored.models[0].frame_sources(), applied.frame_sources());
        let mut flat = restored.clone();
        move_model(&mut flat, &input.drawing_atoms, &input).unwrap();
        assert_eq!(
            flat.models[0].frame_positions(),
            before.models[0].frame_positions()
        );
        app.tab.doc = flat;
        app.changed(restored);
        act(&mut app, Action::ClearCopiedGroup);
        act(&mut app, Action::OpenLinkedModel(center));
        copy_drawing_bond(&mut app, methyl, center);
        replace_terminal_methyl(&mut app, 3);
        assert!(
            app.tab.doc.bonds.iter().all(|b| !b.specifies_stereo()),
            "Step 0 invented a wedge after Undo (methyl={replace_methyl})"
        );
    }
}

#[test]
fn centering_before_substitution_still_restores_step_zero_after_undo() {
    use super::super::{FragmentKind, Structure};
    use reshiki::{document::Document, science::move_model};
    let (mut app, center) = lifted_haloethane();
    let methyl = studio(&app).structure.atoms[1].source.unwrap();
    act(&mut app, Action::SendTo2d);
    let drawing = app.tab.id;
    let before = app.tab.doc.clone();
    let s = Structure::from_document_model(&before, 0).unwrap();
    let input = s.to_qc_frame(0, 1).unwrap();
    let frame = haloethane_conformer(s, -1.);
    move_model(&mut app.tab.doc, &frame.drawing_atoms, &frame).unwrap();
    app.changed(before);
    act(&mut app, Action::OpenLinkedModel(center));
    let tab = app.tab.id;
    act(&mut app, Action::CenterStructure);
    assert!(studio(&app).can_undo());
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    let centered = app.tab.doc.models[0].clone();
    app.select_tab(app.tab_index(tab).unwrap());
    act(&mut app, Action::SelectAtomFromList(1));
    act(&mut app, Action::SelectFragmentKind(FragmentKind::Hydroxyl));
    act(&mut app, Action::AttachActiveFragmentToSelected);
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    assert_eq!(app.tab.doc.atom(methyl).unwrap().element, "O");
    app.select_tab(app.tab_index(tab).unwrap());
    act(&mut app, Action::Undo);
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing);
    let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(
        saved.models[0].frame_positions(),
        centered.frame_positions()
    );
    app.tab.doc = saved.clone();
    move_model(&mut app.tab.doc, &input.drawing_atoms, &input).unwrap();
    app.changed(saved);
    act(&mut app, Action::OpenLinkedModel(center));
    copy_drawing_bond(&mut app, methyl, center);
    replace_terminal_methyl(&mut app, 3);
    assert!(
        app.tab.doc.bonds.iter().all(|b| !b.specifies_stereo()),
        "centering is not a new chemical identity"
    );
}

#[test]
fn studio_clean_resolves_lifted_stereocenter_for_copy_and_preserves_seed_on_undo() {
    use super::super::compute::CleanOutcome;
    use reshiki::document::Document;

    let clean = |coords| CleanOutcome {
        coords,
        engine_label: "MMFF94s".into(),
        delta_e_ev: -0.5,
        fallback_note: None,
        internal_constraint_count: 0,
        held_frozen: 0,
    };

    for mirror in [-1., 1.] {
        let (mut app, center) = lifted_haloethane();
        let tab = app.tab.id;
        assert!(studio(&app).structure.atoms[0].drawing_seed());

        // A rigid translation from Clean must not fabricate a stereocenter.
        let shifted = studio(&app)
            .structure
            .atoms
            .iter()
            .map(|a| [a.xyz[0] + 2., a.xyz[1] - 1., a.xyz[2] + 3.])
            .collect();
        assert!(
            app.tab
                .studio3d
                .as_mut()
                .unwrap()
                .apply_clean_result(Ok(clean(shifted)), false)
        );
        assert!(studio(&app).structure.atoms[0].drawing_seed());

        // A real 3D conformer from Clean clears the flat drawing seed so copying
        // transfers the resolved wedge without first sending back to 2D.
        let resolved = haloethane_conformer(studio(&app).structure.clone(), mirror);
        assert!(
            app.tab
                .studio3d
                .as_mut()
                .unwrap()
                .apply_clean_result(Ok(clean(resolved.positions_angstrom)), false)
        );
        assert!(!studio(&app).structure.atoms[0].drawing_seed());
        copy_side(&mut app, 1, 0);
        assert!(!app.studio_group.as_ref().unwrap().group.structure.atoms[0].drawing_seed());
        let (_, b) = replace_terminal_methyl(&mut app, 2);
        let doc = &app.tab.doc;
        assert!(
            doc.bonds
                .iter()
                .any(|bond| bond.a == b && bond.specifies_stereo()),
            "mirror={mirror}: expected wedge after Studio Clean"
        );

        // Sending the cleaned model to 2D and reopening keeps the resolved center.
        app.select_tab(app.tab_index(tab).unwrap());
        act(&mut app, Action::SendTo2d);
        let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
        let mut reopened = App::new().0;
        reopened.tab.busy = false;
        reopened.tab.doc = saved;
        act(&mut reopened, Action::OpenLinkedModel(center));
        assert!(!studio(&reopened).structure.atoms[0].drawing_seed());
        copy_side(&mut reopened, 1, 0);
        assert_marked_ethane_copy(reopened);

        // Undoing Clean restores the flat drawing seed so copying stays unassigned.
        app.select_tab(app.tab_index(tab).unwrap());
        act(&mut app, Action::Undo);
        assert!(studio(&app).structure.atoms[0].drawing_seed());
        act(&mut app, Action::ClearCopiedGroup);
        copy_side(&mut app, 1, 0);
        assert!(app.studio_group.as_ref().unwrap().group.structure.atoms[0].drawing_seed());
        replace_terminal_methyl(&mut app, 2);
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .all(|bond| !bond.specifies_stereo()),
            "mirror={mirror}: Undo of Studio Clean must restore the flat drawing seed"
        );

        // Redoing Clean brings the resolved 3D center back.
        app.select_tab(app.tab_index(tab).unwrap());
        act(&mut app, Action::Redo);
        assert!(!studio(&app).structure.atoms[0].drawing_seed());
    }
}

#[test]
fn geometry_only_update_after_studio_clean_syncs_drawing_seed_metadata_across_reopen() {
    use super::super::compute::CleanOutcome;
    use reshiki::document::Document;

    let (mut app, center) = lifted_haloethane();
    let studio_tab = app.tab.id;
    // First SendTo2d creates the linked model with all flat drawing seeds set.
    act(&mut app, Action::SendTo2d);
    let drawing_tab = app.tab.id;
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.models[0].drawing_seeds, vec![true; 4]);

    // Switch back to Studio, run Clean to resolve the center, then update the
    // existing linked model in place (Update::Geometry path).
    app.select_tab(app.tab_index(studio_tab).unwrap());
    let resolved = haloethane_conformer(studio(&app).structure.clone(), 1.);
    assert!(app.tab.studio3d.as_mut().unwrap().apply_clean_result(
        Ok(CleanOutcome {
            coords: resolved.positions_angstrom,
            engine_label: "MMFF94s".into(),
            delta_e_ev: -0.5,
            fallback_note: None,
            internal_constraint_count: 0,
            held_frozen: 0,
        }),
        false,
    ));
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing_tab);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert!(
        !app.tab.doc.models[0].drawing_seeds[0],
        "Update::Geometry must clear the resolved center's drawing seed"
    );

    // Reopening from native JSON must preserve the resolved stereocenter for copy.
    let saved = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let (mut reopened, _) = App::new();
    reopened.tab.busy = false;
    reopened.tab.doc = saved;
    act(&mut reopened, Action::OpenLinkedModel(center));
    assert!(!studio(&reopened).structure.atoms[0].drawing_seed());
    copy_side(&mut reopened, 1, 0);
    assert_marked_ethane_copy(reopened);

    // Undoing Clean and updating the linked model in place restores the flat seed.
    app.select_tab(app.tab_index(studio_tab).unwrap());
    act(&mut app, Action::Undo);
    act(&mut app, Action::SendTo2d);
    assert_eq!(app.tab.id, drawing_tab);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.models[0].drawing_seeds, vec![true; 4]);
    let saved_undo = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    let (mut reopened_undo, _) = App::new();
    reopened_undo.tab.busy = false;
    reopened_undo.tab.doc = saved_undo;
    act(&mut reopened_undo, Action::OpenLinkedModel(center));
    assert!(studio(&reopened_undo).structure.atoms[0].drawing_seed());
    copy_side(&mut reopened_undo, 1, 0);
    replace_terminal_methyl(&mut reopened_undo, 2);
    assert!(
        reopened_undo
            .tab
            .doc
            .bonds
            .iter()
            .all(|bond| !bond.specifies_stereo()),
        "Undoing Clean and updating via Update::Geometry must not invent a wedge"
    );
}
