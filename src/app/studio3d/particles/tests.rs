use super::super::{Action, InspectorPage, Preset, RenderStyle};
use super::*;
use crate::app::App;

#[test]
fn invalid_nanoparticle_inputs_cannot_create_from_an_old_preview() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let source = app.tab.id;
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Cell));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.collapsed_sections.contains(SECTION));
    assert!(studio.particle.preview.get().is_none());
    let _ = app.studio3d_action(Action::ToggleSection(SECTION));
    let builder = &app.tab.studio3d.as_ref().unwrap().particle;
    let pt = builder.preview().unwrap();
    assert_eq!(pt.element, "Pt");
    assert_eq!(pt.sites.positions.len(), 55);
    assert!((pt.sites.radius - 5.55).abs() < 1e-8);
    assert!(std::ptr::eq(pt, builder.preview().unwrap()));
    for edit in [
        Edit::Element("Au2".into()),
        Edit::Spacing("NaN".into()),
        Edit::Spacing("0".into()),
        Edit::Radius("2".into()),
    ] {
        let _ = app.studio3d_action(Action::EditParticle(Edit::Preset("Au", "2.88")));
        let _ = app.studio3d_action(Action::EditParticle(edit));
        let builder = &app.tab.studio3d.as_ref().unwrap().particle;
        assert!(builder.preview.get().is_none());
        assert!(builder.preview().is_err());
        let _ = app.studio3d_action(Action::CreateNanoparticle);
        assert_eq!(source, app.tab.id);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.is_blank());
        assert!(studio.undo_stack.is_empty());
    }
    let _ = app.studio3d_action(Action::EditParticle(Edit::Shape(
        Shape::TruncatedIcosahedron,
    )));
    let _ = app.studio3d_action(Action::CreateNanoparticle);
    assert_ne!(source, app.tab.id);
    let cage = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(cage.structure.atoms.len(), 60);
    assert_eq!(cage.structure.bonds.len(), 90);
    app.select_tab(app.tab_index(source).unwrap());
    assert!(app.tab.studio3d.as_ref().unwrap().is_blank());
}

#[test]
fn create_nanoparticle_keeps_the_periodic_source_and_opens_one_unsaved_cluster() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::NaCl));
    let source = app.tab.id;
    app.tab.studio3d.as_mut().unwrap().selection = vec![0];
    let _ = app.studio3d_action(Action::NudgeSelected([0.1, 0., 0.]));
    let original = app.tab.studio3d.as_ref().unwrap();
    let xyz = original.structure.atoms[0].xyz;
    let history = original.undo_stack.len();
    let _ = app.studio3d_action(Action::EditParticle(Edit::Shape(Shape::Icosahedron)));
    let _ = app.studio3d_action(Action::EditParticle(Edit::Preset("Au", "2.88")));
    let _ = app.studio3d_action(Action::CreateNanoparticle);
    assert_ne!(app.tab.id, source);
    let cluster = app.tab.studio3d.as_ref().unwrap();
    assert!(cluster.is_dirty());
    assert!(cluster.structure.cell.is_none());
    assert_eq!(cluster.repeat, [1; 3]);
    assert_eq!(cluster.structure.atoms.len(), 13);
    assert!(
        cluster
            .structure
            .atoms
            .iter()
            .all(|atom| atom.element == "Au" && len3(atom.xyz) <= 2.88 + 1e-8)
    );
    assert!(cluster.structure.bonds.is_empty());
    assert_eq!(cluster.render_style, RenderStyle::SpaceFilling);
    assert!(cluster.undo_stack.is_empty());
    assert!(cluster.selection.is_empty());
    assert_eq!(cluster.particle.shape, Shape::Icosahedron);
    assert_eq!(cluster.particle.element, "Au");
    assert!(!cluster.collapsed_sections.contains(super::SECTION));
    let generated = cluster.particle.preview().unwrap() as *const _;
    let _ = app.studio3d_action(Action::EditParticle(Edit::Shells("2".into())));
    let next = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(next.particle.preview().unwrap().sites.positions.len(), 55);
    assert_eq!(next.structure.atoms.len(), 13);
    app.select_tab(app.tab_index(source).unwrap());
    let old = app.tab.studio3d.as_ref().unwrap();
    assert!(old.is_dirty());
    assert!(old.structure.cell.is_some());
    assert_eq!(old.structure.atoms[0].xyz, xyz);
    assert_eq!(old.undo_stack.len(), history);
    assert_eq!(old.particle.element, "Au");
    assert_eq!(old.particle.shells, "1");
    assert!(std::ptr::eq(generated, old.particle.preview().unwrap()));
}

#[test]
fn nanoparticle_cage_keeps_its_own_material_and_only_bonds_carbon_edges() {
    let mut builder = Builder::default();
    builder.edit(Edit::Radius(String::new()));
    assert!(builder.preview().is_err());
    builder.edit(Edit::Shape(Shape::Cuboctahedron));
    builder.edit(Edit::Shells("1.5".into()));
    assert!(builder.preview().is_err());
    builder.edit(Edit::Shape(Shape::TruncatedIcosahedron));
    let carbon = builder.preview().unwrap().structure();
    assert_eq!(carbon.atoms.len(), 60);
    assert_eq!(carbon.bonds.len(), 90);
    let mut degree = [0; 60];
    for b in &carbon.bonds {
        let length = len3(sub3(carbon.atoms[b.a].xyz, carbon.atoms[b.b].xyz));
        assert!((length - 1.42).abs() < 1e-8);
        degree[b.a] += 1;
        degree[b.b] += 1;
    }
    assert_eq!(degree, [3; 60]);
    builder.edit(Edit::Element(" au ".into()));
    builder.edit(Edit::Spacing("2.88".into()));
    builder.edit(Edit::Shape(Shape::TruncatedOctahedron));
    builder.edit(Edit::Shells("1".into()));
    let pt = builder.preview().unwrap();
    assert_eq!(pt.element, "Pt");
    assert_eq!(pt.sites.positions.len(), 38);
    builder.edit(Edit::Shape(Shape::TruncatedIcosahedron));
    let au = builder.preview().unwrap();
    assert_eq!(au.element, "Au");
    assert_eq!(au.spacing, 2.88);
    assert!(au.structure().bonds.is_empty());
}

#[test]
fn carbon_cage_has_one_double_bond_per_atom_and_no_missing_hydrogens() {
    use reshiki::document::Document;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::EditParticle(Edit::Shape(
        Shape::TruncatedIcosahedron,
    )));
    let _ = app.studio3d_action(Action::CreateNanoparticle);
    let cage = &mut app.tab.studio3d.as_mut().unwrap().structure;
    assert_eq!(cage.add_hydrogens(), 0);
    assert_eq!(cage.bonds.iter().filter(|b| b.order == 2).count(), 30);
    assert!((0..60).all(|i| cage.bond_order_sum(i) == 4));

    // The 60 single bonds must form the 12 separate pentagons.
    let mut seen = [false; 60];
    for i in 0..60 {
        if seen[i] {
            continue;
        }
        let mut component = vec![i];
        let mut count = 0;
        while let Some(atom) = component.pop() {
            if std::mem::replace(&mut seen[atom], true) {
                continue;
            }
            count += 1;
            for edge in cage.bonds.iter().filter(|b| b.order == 1) {
                if edge.a == atom {
                    component.push(edge.b);
                }
                if edge.b == atom {
                    component.push(edge.a);
                }
            }
        }
        assert_eq!(count, 5);
    }

    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.models.len(), 1);
    let mut linked = Structure::from_document_model(&doc, 0).unwrap();
    assert_eq!(linked.formula_unicode(), "C₆₀");
    assert_eq!(linked.add_hydrogens(), 0);
}

#[test]
fn particle_table_all_elements_change_only_the_new_particle() {
    use super::super::{Studio, handle_studio_local_action as apply};
    let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    apply(&mut s, Action::SelectAtomFromList(0));
    apply(&mut s, Action::SelectPage(InspectorPage::Cell));
    apply(&mut s, Action::ToggleSection(SECTION));
    apply(
        &mut s,
        Action::EditParticle(Edit::Shape(Shape::Icosahedron)),
    );
    let original = s.structure.clone();
    let active = s.active_element.clone();
    let tool = s.tool;
    let mut count = 0;
    for el in reshiki::chemistry::ELEMENTS.iter().skip(1) {
        apply(&mut s, Action::SetPeriodicPicker(Some(TABLE_ID)));
        let pick = Action::PickPeriodicElement(s.periodic_picker_visit, el.symbol.to_owned());
        apply(&mut s, pick);
        assert!(s.periodic_picker_opener.is_none());
        assert_eq!(s.particle.symbol(), Some(el.symbol));
        let preview = s.particle.preview().unwrap();
        assert!(std::ptr::eq(preview, s.particle.preview().unwrap()));
        let product = preview.structure();
        assert_eq!(product.atoms.len(), 13);
        assert!(product.atoms.iter().all(|a| a.element == el.symbol));
        assert_eq!(s.structure, original);
        assert_eq!(s.selection, [0]);
        assert_eq!(s.active_element, active);
        assert_eq!(s.tool, tool);
        assert_eq!(s.page, InspectorPage::Cell);
        assert!(s.undo_stack.is_empty());
        count += 1;
    }
    assert_eq!(count, 118);
    // A hidden or canceled picker can't turn a queued pick into an atom tool change.
    for dismiss in [
        Action::SetPeriodicPicker(None),
        Action::ToggleSection(SECTION),
        Action::SelectPage(InspectorPage::Build),
    ] {
        apply(&mut s, Action::SetPeriodicPicker(Some(TABLE_ID)));
        let pick = Action::PickPeriodicElement(s.periodic_picker_visit, "Br".to_owned());
        apply(&mut s, dismiss);
        apply(&mut s, pick);
        assert!(s.periodic_picker_opener.is_none());
        assert_eq!(s.particle.symbol(), Some("Og"));
        assert_eq!(s.active_element, active);
    }
}

#[test]
fn particle_spacing_tracks_the_element_until_edited_and_keeps_the_cage_separate() {
    let mut b = Builder::default();
    for (input, symbol, d) in [
        (" w ", "W", "2.74"),
        ("mg", "Mg", "3.21"),
        ("Lu", "Lu", "3.50"),
        ("Au", "Au", "2.88"),
    ] {
        b.edit(Edit::Element(input.into()));
        assert_eq!(b.symbol(), Some(symbol));
        assert_eq!(b.spacing, d);
        assert_eq!(b.spacing_source, SpacingSource::Example);
    }
    b.edit(Edit::Element("Nd".into()));
    assert_eq!(b.spacing_source, SpacingSource::CovalentRadii);
    assert_eq!(
        b.spacing,
        format!("{:.2}", Structure::covalent_distance("Nd", "Nd", 1))
    );
    b.edit(Edit::Spacing("2.83".into()));
    b.edit(Edit::Element("W".into()));
    assert_eq!(b.spacing, "2.83");
    b.edit(Edit::Shape(Shape::TruncatedIcosahedron));
    assert_eq!(b.spacing, "1.42");
    assert_eq!(b.spacing_source, SpacingSource::Example);
    b.edit(Edit::Shape(Shape::Bcc));
    assert_eq!(b.spacing_source, SpacingSource::Manual);
    assert_eq!(b.spacing, "2.83");
    b.edit(Edit::Preset("Pt", "2.775"));
    b.edit(Edit::Element("W".into()));
    b.edit(Edit::Radius("3.3".into()));
    assert_eq!(b.spacing, "2.74");
    assert_eq!(b.preview().unwrap().sites.positions.len(), 15);
    b.edit(Edit::Element("Xx".into()));
    assert!(b.preview().is_err());
}
