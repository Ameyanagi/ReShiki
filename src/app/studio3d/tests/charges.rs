use super::super::Action;
use crate::app::{App, Message};
use reshiki::document::Point;
use reshiki::models3d::surface::{Figure, OrbitalRef, Panel};

#[test]
fn cluster_paste_copies_formal_charge_and_keeps_destination_input_overrides() {
    use super::super::InputField;

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let donor = app.tab.studio3d.as_mut().unwrap();
    let na = donor.structure.add_atom("Na", [0.; 3], None);
    let cl = donor.structure.add_atom("Cl", [2.4, 0., 0.], None);
    donor.structure.atoms[na].charge = 1;
    donor.structure.atoms[cl].charge = -1;
    donor.selection = vec![cl];
    let _ = app.studio3d_action(Action::CopyCluster);

    // Auto follows the copied chloride. Explicit inputs request a neutral doublet.
    for (charge, spin, expected) in [("", "", (-1, 1)), ("0", "2", (0, 2))] {
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::InputField(InputField::Charge, charge.into()));
        let _ = app.studio3d_action(Action::InputField(InputField::Multiplicity, spin.into()));
        for action in [Action::PasteCluster, Action::Undo, Action::Redo] {
            let undone = matches!(action, Action::Undo);
            let _ = app.studio3d_action(action);
            let tab = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(tab.input.charge, charge);
            assert_eq!(tab.input.multiplicity, spin);
            if undone {
                assert!(tab.structure.atoms.is_empty());
            } else {
                assert_eq!(tab.structure.total_charge(), -1);
                assert_eq!(
                    tab.input.electronic_state(&tab.structure).unwrap(),
                    expected
                );
            }
        }
    }
}

#[test]
fn hydrogen_completion_respects_formal_charge_and_existing_bonds() {
    for (symbol, charge, expected) in [
        ("N", 1, 4),
        ("N", -1, 2),
        ("O", 1, 3),
        ("O", -1, 1),
        ("O", -2, 0),
        ("C", 1, 3),
        ("C", -1, 3),
        ("B", -1, 4),
        ("S", -1, 1),
        ("P", 1, 4),
    ] {
        let mut s = super::Structure::empty();
        let site = s.add_atom(symbol, [0.; 3], None);
        s.atoms[site].charge = charge;
        assert_eq!(s.add_hydrogens(), expected, "{symbol} {charge:+}");
        assert_eq!(s.atoms[site].charge, charge);
        assert_eq!(s.add_hydrogens(), 0);
        assert!(s.add_single_valence_h(site).is_err());
        if expected == 4 {
            for i in 1..=4 {
                for j in 1..i {
                    let angle = s.measure_angle_deg(i, site, j).unwrap();
                    assert!((angle - 109.47).abs() < 0.01, "{symbol} {charge:+}");
                }
            }
        }
    }
}

#[test]
fn hydrogen_completion_distinguishes_hydroxide_from_hydronium() {
    let mut s = super::Structure::empty();
    let oxygen = s.add_atom("O", [0.; 3], None);
    s.add_atom("H", [0.97, 0., 0.], Some(oxygen));
    s.atoms[oxygen].charge = -1;
    assert_eq!(s.remaining_valence(oxygen), Some(0));
    assert!(s.add_single_valence_h(oxygen).is_err());
    assert_eq!(s.add_hydrogens(), 0);

    s.atoms[oxygen].charge = 1;
    s.add_atom("H", [-0.24, 0.94, 0.], Some(oxygen));
    s.add_single_valence_h(oxygen).unwrap();
    assert_eq!(s.add_hydrogens(), 0);
    assert!(s.add_single_valence_h(oxygen).is_err());
}

#[test]
fn replacing_ammonium_nitrogen_with_oxygen_leaves_hydronium() {
    use super::super::structure::{ElementGeometry, ElementPlacement};
    let mut s = super::Structure::empty();
    let n = s.add_atom("N", [0.; 3], None);
    s.atoms[n].charge = 1;
    assert_eq!(s.add_hydrogens(), 4);
    s.place_element_fragment(
        "O",
        ElementGeometry::Bare,
        ElementPlacement::ReplaceAtomInPlace(n),
    )
    .unwrap();
    assert_eq!(s.atoms[n].charge, 1);
    assert_eq!(s.bond_order_sum(n), 3);
    assert_eq!(s.add_hydrogens(), 0);
}

#[test]
fn hydrogen_completion_keeps_manual_hypervalent_placement_available() {
    for (symbol, typical, maximum) in [("P", 3, 5), ("S", 2, 6)] {
        let mut s = super::Structure::empty();
        let site = s.add_atom(symbol, [0.; 3], None);
        assert_eq!(s.add_hydrogens(), typical);
        for _ in typical..maximum {
            s.add_single_valence_h(site).unwrap();
        }
        assert!(s.add_single_valence_h(site).is_err());
    }
}

#[test]
fn linked_charges_follow_drawing_ids_past_interleaved_hydrogens() {
    let (mut app, _) = App::new();
    let sodium = app.tab.doc.add_atom("Na", Point::new(100., 0.));
    app.tab.doc.atom_mut(sodium).unwrap().charge = 1;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio_index = app.tab_index(app.tab.id).unwrap();
    let structure = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let n = structure.add_atom("N", [0.; 3], None);
    structure.add_atom("H", [-1., 0., 0.], Some(n));
    let o = structure.add_atom("O", [1.4, 0., 0.], Some(n));
    structure.atoms[n].charge = 1;
    let _ = app.studio3d_action(Action::SendTo2d);
    let sources = app.tab.doc.models[0].frame_sources();
    let nitrogen = sources[0].unwrap();
    let oxygen = sources[1].unwrap();
    assert_eq!(sources[2], None);
    assert_eq!(app.tab.doc.atom(nitrogen).unwrap().charge, 1);

    app.select_tab(studio_index);
    for (index, charge) in [(n, 0), (o, -1)] {
        app.tab.studio3d.as_mut().unwrap().selection = vec![index];
        let _ = app.studio3d_action(Action::SetAtomCharge(charge));
    }
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.models[0].frame_sources(), sources);
    assert_eq!(app.tab.doc.atom(nitrogen).unwrap().charge, 0);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, -1);
    assert_eq!(app.tab.doc.atom(sodium).unwrap().charge, 1);
    assert!(!app.tab.doc.models[0].is_stale(&app.tab.doc));

    app.select_tab(studio_index);
    app.tab.studio3d.as_mut().unwrap().selection = vec![o];
    let _ = app.studio3d_action(Action::SetAtomCharge(0));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, 0);
    assert!(!app.tab.doc.models[0].is_stale(&app.tab.doc));
}

#[test]
fn charge_only_update_and_orbital_removal_are_one_undo_step() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let structure = &mut app.tab.studio3d.as_mut().unwrap().structure;
    structure.add_atom("C", [0.; 3], None);
    structure.add_atom("O", [1.4, 0., 0.], Some(0));
    let _ = app.studio3d_action(Action::SendTo2d);
    // Only file-derived models can carry an explicit frame permutation.
    app.tab.doc.models[0] = app.tab.doc.models[0]
        .clone()
        .with_cell(&app.tab.doc, None, vec![]);
    let model = &mut app.tab.doc.models[0];
    model.frame_atom_order = vec![1, 0];
    let oxygen = model.frame_sources()[0].unwrap();
    let figure = Figure {
        orbital: OrbitalRef {
            result: "orbital".into(),
            spin: reshiki::qcdata::Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso: 0.04,
        look: Default::default(),
        snapshot: None,
    };
    model.surface = Some(figure.clone());
    model.panels.push(Panel {
        figure,
        caption: "HOMO".into(),
    });
    let original = model.clone();
    reshiki::models3d::require_version(&mut app.tab.doc);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().structure.atoms[0].source,
        Some(oxygen)
    );
    app.tab.studio3d.as_mut().unwrap().selection = vec![0];
    let _ = app.studio3d_action(Action::SetAtomCharge(-1));
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, -1);
    assert_eq!(
        app.tab.doc.models[0].frame_positions(),
        original.frame_positions()
    );
    assert!(app.tab.doc.models[0].surface.is_none());
    assert!(app.tab.doc.models[0].panels.is_empty());

    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, 0);
    assert_eq!(app.tab.doc.models[0], original);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, -1);
    assert!(app.tab.doc.models[0].surface.is_none());
    assert!(app.tab.doc.models[0].panels.is_empty());
}

#[test]
fn a_charged_or_labelled_implicit_hydrogen_becomes_explicit_in_a_new_model() {
    for (charge, isotope) in [(1, None), (0, Some(2))] {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let studio_index = app.tab_index(app.tab.id).unwrap();
        let structure = &mut app.tab.studio3d.as_mut().unwrap().structure;
        let oxygen = structure.add_atom("O", [0.; 3], None);
        let hydrogen = structure.add_atom("H", [0.96, 0., 0.], Some(oxygen));
        let _ = app.studio3d_action(Action::SendTo2d);
        let original = app.tab.doc.models[0].clone();
        assert_eq!(original.hydrogens.len(), 1);

        app.select_tab(studio_index);
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.selection = vec![hydrogen];
        studio.structure.atoms[hydrogen].isotope = isotope;
        let _ = app.studio3d_action(Action::SetAtomCharge(charge));
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_eq!(app.tab.doc.models[0], original);
        let charged = &app.tab.doc.models[1];
        assert!(charged.hydrogens.is_empty());
        let h = app
            .tab
            .doc
            .atom(charged.frame_sources()[1].unwrap())
            .unwrap();
        assert_eq!(h.element, "H");
        assert_eq!(h.charge, i32::from(charge));
        assert_eq!(h.isotope, u32::from(isotope.unwrap_or(0)));
    }
}

#[test]
fn isotope_labels_survive_both_import_paths_and_linked_edits() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let structure = &mut app.tab.studio3d.as_mut().unwrap().structure;
    let carbon = structure.add_atom("C", [0.; 3], None);
    let oxygen = structure.add_atom("O", [1.2, 0., 0.], Some(carbon));
    structure.atoms[carbon].isotope = Some(13);
    let _ = app.studio3d_action(Action::SendTo2d);
    let sources = app.tab.doc.models[0].frame_sources();
    let c = sources[carbon].unwrap();
    let o = sources[oxygen].unwrap();
    let lifted = super::Structure::from_document_2d(&app.tab.doc, &[c, o]).unwrap();
    assert_eq!(
        lifted.to_qc_frame(0, 1).unwrap().isotopes,
        [13, 0, 0, 0, 0, 0]
    );

    let model = app.tab.doc.models[0]
        .clone()
        .with_cell(&app.tab.doc, None, vec![]);
    app.tab.doc.models[0] = model;
    app.tab.doc.models[0].frame_atom_order = vec![1, 0];
    reshiki::models3d::require_version(&mut app.tab.doc);
    let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
    let atoms = &mut app.tab.studio3d.as_mut().unwrap().structure.atoms;
    assert_eq!((atoms[0].isotope, atoms[1].isotope), (None, Some(13)));
    atoms[0].isotope = Some(18);
    atoms[1].isotope = None;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(app.tab.doc.models.len(), 2);
    assert_eq!(app.tab.doc.atom(c).unwrap().isotope, 13);
    assert_eq!(app.tab.doc.atom(o).unwrap().isotope, 0);
    let edited = super::Structure::from_document_model(&app.tab.doc, 1).unwrap();
    assert_eq!(edited.to_qc_frame(0, 1).unwrap().isotopes, [18, 0]);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(app.tab.doc.atom(c).unwrap().isotope, 13);
    assert_eq!(app.tab.doc.atom(o).unwrap().isotope, 0);
}

#[test]
fn linear_symmetry_distinguishes_hydrogen_isotopologues_in_any_orientation() {
    let mut s = super::Structure::empty();
    let a = s.add_atom("H", [1.0, 2.0, 3.0], None);
    let b = s.add_atom("H", [1.3, 2.4, 3.55], Some(a));
    assert_eq!(s.detect_point_group(0.25), "D∞h");
    s.atoms[a].isotope = Some(2);
    assert_eq!(s.detect_point_group(0.25), "C∞v");
    s.atoms[b].isotope = Some(2);
    assert_eq!(s.detect_point_group(0.25), "D∞h");
}

#[test]
fn symmetrization_does_not_average_distinct_oxygen_isotopes() {
    let mut s = super::Structure::empty();
    let carbon = s.add_atom("C", [0.; 3], None);
    let left = s.add_atom("O", [-1.16, 0., 0.], Some(carbon));
    let right = s.add_atom("O", [1.20, 0., 0.], Some(carbon));
    assert_eq!(s.detect_point_group(0.18), "D∞h");
    s.atoms[left].isotope = Some(16);
    s.atoms[right].isotope = Some(18);
    assert_eq!(s.detect_point_group(0.18), "C∞v");
    assert_eq!(s.symmetrize(0.18), "C∞v");
    assert!((s.measure_distance(carbon, left).unwrap() - 1.16).abs() < 1e-10);
    assert!((s.measure_distance(carbon, right).unwrap() - 1.20).abs() < 1e-10);
}

#[test]
fn deuteration_removes_the_twofold_axis_of_water() {
    let mut s = super::Structure::empty();
    let oxygen = s.add_atom("O", [0.; 3], None);
    s.add_atom("H", [-0.76, 0.59, 0.], Some(oxygen));
    let hydrogen = s.add_atom("H", [0.76, 0.59, 0.], Some(oxygen));
    assert_eq!(s.detect_point_group(0.25), "C2v");
    s.atoms[hydrogen].isotope = Some(2);
    assert_eq!(s.detect_point_group(0.25), "Cs");
    assert_eq!(s.symmetrize(0.18), "Cs");
}

#[test]
fn molecular_exports_follow_charge_edits_undo_redo_and_overrides() {
    use super::super::{InputField, handle_studio_local_action};
    use super::{InputFormat, Preset, Structure, Studio, generate_files};

    let mut tab = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let check = |tab: &mut Studio, charge: i32, mult: u32| {
        for (format, expected) in [
            (InputFormat::Gaussian, format!("\n{charge} {mult}\n")),
            (InputFormat::Orca, format!("* xyz {charge} {mult}\n")),
            (InputFormat::Gamess, format!("ICHARG={charge} MULT={mult} ")),
        ] {
            handle_studio_local_action(tab, Action::SetInputFormat(format));
            let files = generate_files(&tab.structure, &tab.input, &tab.compute).unwrap();
            assert!(
                files[0].text.contains(&expected),
                "expected {expected:?} in {}",
                files[0].text
            );
        }
    };
    check(&mut tab, 0, 1);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
    handle_studio_local_action(&mut tab, Action::SetAtomCharge(1));
    check(&mut tab, 1, 2);
    handle_studio_local_action(&mut tab, Action::Undo);
    check(&mut tab, 0, 1);
    handle_studio_local_action(&mut tab, Action::Redo);
    check(&mut tab, 1, 2);
    handle_studio_local_action(&mut tab, Action::InputField(InputField::Charge, "0".into()));
    check(&mut tab, 0, 1);
    handle_studio_local_action(
        &mut tab,
        Action::InputField(InputField::Multiplicity, "3".into()),
    );
    handle_studio_local_action(&mut tab, Action::Undo);
    check(&mut tab, 0, 3);
    handle_studio_local_action(&mut tab, Action::Redo);
    check(&mut tab, 0, 3);
    for field in [InputField::Charge, InputField::Multiplicity] {
        handle_studio_local_action(&mut tab, Action::InputField(field, String::new()));
    }
    check(&mut tab, 1, 2);
    for (field, invalid) in [(InputField::Charge, "+"), (InputField::Multiplicity, "0")] {
        handle_studio_local_action(&mut tab, Action::InputField(field, invalid.into()));
        assert!(generate_files(&tab.structure, &tab.input, &tab.compute).is_err());
        handle_studio_local_action(&mut tab, Action::LoadPreset(Preset::Ethanol));
        check(&mut tab, 0, 1);
    }
}

#[test]
fn element_replacement_clears_only_changed_isotope_labels() {
    use super::super::{
        handle_studio_local_action,
        structure::{ElementGeometry, ElementPlacement},
    };
    use super::{Structure, Studio};
    let mut s = Structure::empty();
    let c = s.add_atom("C", [0.; 3], None);
    let h = s.add_atom("H", [1., 0., 0.], Some(c));
    s.atoms[c].isotope = Some(13);
    s.atoms[h].isotope = Some(2);
    let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(c));
    handle_studio_local_action(&mut tab, Action::SubstituteSelected("C".into()));
    assert_eq!(tab.atom_isotope_input, "13");
    handle_studio_local_action(&mut tab, Action::SubstituteSelected("Pt".into()));
    assert_eq!(tab.structure.atoms[c].isotope, None);
    assert!(tab.atom_isotope_input.is_empty());
    assert_eq!(tab.structure.to_qc_frame(0, 2).unwrap().isotopes, [0, 2]);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, s);
    s.place_element_fragment(
        "N",
        ElementGeometry::TrigonalPlanar,
        ElementPlacement::ReplaceAtomInPlace(c),
    )
    .unwrap();
    assert_eq!(s.atoms[c].isotope, None);
    s.place_element_fragment(
        "F",
        ElementGeometry::Terminal,
        ElementPlacement::ReplaceHydrogen(h),
    )
    .unwrap();
    assert_eq!(s.atoms[h].isotope, None);
}

#[test]
fn symmetric_top_mirror_can_bisect_two_outer_sites() {
    // Six equivalent pairs, with neither atom on a vertical mirror.
    let mut s = super::Structure::empty();
    for i in 0..6 {
        for offset in [-11., 11.] {
            let phi = (17. + 60. * f64::from(i) + offset).to_radians();
            s.add_atom("C", [3. * phi.cos(), 3. * phi.sin(), 0.], None);
        }
    }
    s.rotate_atoms(&(0..12).collect::<Vec<_>>(), [3., -1., 2.], 41.);
    assert_eq!(s.detect_point_group(0.05), "D6h");
    assert_eq!(s.symmetrize(0.05), "D6h");
    assert_eq!(s.detect_point_group(1e-8), "D6h");
}

#[test]
fn symmetric_top_square_planar_and_pyramidal_groups_survive_rotation() {
    for (sides, height, group) in [(4, 0., "D4h"), (4, 1., "C4v"), (6, 1., "C6v")] {
        let mut s = super::Structure::empty();
        let center = s.add_atom("Pt", [0., 0., height], None);
        for i in 0..sides {
            let phi = f64::from(i) * std::f64::consts::TAU / f64::from(sides);
            s.add_atom("Cl", [2. * phi.cos(), 2. * phi.sin(), 0.], Some(center));
        }
        s.rotate_atoms(&(0..s.atoms.len()).collect::<Vec<_>>(), [2., -1., 3.], 41.);
        assert_eq!(s.detect_point_group(0.05), group);
        assert_eq!(s.symmetrize(0.05), group);
        assert_eq!(s.detect_point_group(1e-8), group);
    }
}

#[test]
fn symmetric_top_eclipsed_ferrocene_keeps_d5h_after_rotation() {
    let mut s = super::Structure::preset(super::Preset::Ferrocene);
    assert_eq!(s.detect_point_group(0.25), "D5h");
    let all = (0..s.atoms.len()).collect::<Vec<_>>();
    s.rotate_atoms(&all, [2., -1., 3.], 41.);
    assert_eq!(s.detect_point_group(0.05), "D5h");
    s.atoms[1].isotope = Some(13);
    assert_ne!(s.detect_point_group(0.25), "D5h");
}

#[test]
fn symmetric_top_staggered_ethane_and_ferrocene_have_inversion_symmetry() {
    use super::{Preset, Structure};
    let mut ethane = Structure::empty();
    for sign in [-1., 1.] {
        let carbon = ethane.add_atom("C", [0., 0., sign * 0.77], None);
        for i in 0..3 {
            let angle = f64::from(i) * std::f64::consts::TAU / 3.;
            ethane.add_atom(
                "H",
                [sign * angle.cos(), sign * angle.sin(), sign * 1.13],
                Some(carbon),
            );
        }
    }
    let mut ferrocene = Structure::preset(Preset::Ferrocene);
    ferrocene.rotate_atoms(&(11..21).collect::<Vec<_>>(), [0., 0., 1.], 36.);
    for (mut s, group) in [(ethane, "D3d"), (ferrocene, "D5d")] {
        let all = (0..s.atoms.len()).collect::<Vec<_>>();
        s.rotate_atoms(&all, [2., -1., 3.], 41.);
        assert_eq!(s.detect_point_group(0.05), group);
        s.atoms[2].xyz[0] += 0.06;
        assert_eq!(s.detect_point_group(0.18), group);
        assert_eq!(s.symmetrize(0.18), group);
        assert_eq!(s.detect_point_group(1e-8), group);
    }
}

#[test]
fn symmetrize_preserves_the_orientation_of_an_exact_ring() {
    let mut s = super::Structure::preset(super::Preset::Benzene);
    let all = (0..s.atoms.len()).collect::<Vec<_>>();
    s.rotate_atoms(&all, [0., 0., 1.], 1.);
    let before = s.clone();
    assert_eq!(s.symmetrize(0.18), "D6h");
    assert_eq!(s, before);
}

#[test]
fn symmetrize_rounds_stretched_ferrocene_and_benzene_rings() {
    use super::{Preset, Structure};
    for (preset, group, first, count) in [
        (Preset::Ferrocene, "D5h", 1, 5),
        (Preset::Benzene, "D6h", 0, 6),
    ] {
        let mut s = Structure::preset(preset);
        let edge = s.measure_distance(first, first + 1).unwrap();
        for atom in &mut s.atoms {
            atom.xyz[0] *= 1.05;
        }
        let all = (0..s.atoms.len()).collect::<Vec<_>>();
        s.rotate_atoms(&all, [2., -1., 3.], 41.);
        assert_eq!(s.detect_point_group(0.18), group);
        assert_ne!(s.detect_point_group(0.05), group);
        let mut frozen = s.clone();
        frozen.atoms[first].frozen = true;
        frozen.symmetrize(0.18);
        assert_eq!(frozen.atoms[first].xyz, s.atoms[first].xyz);
        assert_eq!(s.symmetrize(0.18), group);
        assert_eq!(s.detect_point_group(1e-8), group);
        for i in 0..count {
            let distance = s
                .measure_distance(first + i, first + (i + 1) % count)
                .unwrap();
            assert!((distance - edge * 1.025).abs() < 1e-8);
        }
    }
}

#[test]
fn symmetric_top_prolate_methyl_chloride_has_c3v_symmetry() {
    let mut s = super::Structure::empty();
    let c = s.add_atom("C", [0.; 3], None);
    s.add_atom("Cl", [0., 0., 1.78], Some(c));
    for i in 0..3 {
        let angle = f64::from(i) * std::f64::consts::TAU / 3.;
        s.add_atom("H", [angle.cos(), angle.sin(), -0.36], Some(c));
    }
    s.rotate_atoms(&[0, 1, 2, 3, 4], [1., 2., 3.], 37.);
    assert_eq!(s.detect_point_group(0.05), "C3v");
    s.atoms[2].xyz[0] += 0.08;
    assert_eq!(s.detect_point_group(0.18), "C3v");
    assert_eq!(s.symmetrize(0.18), "C3v");
    assert_eq!(s.detect_point_group(1e-8), "C3v");
}

#[test]
fn symmetric_top_oblate_boron_trifluoride_keeps_d3h_symmetry() {
    let mut s = super::Structure::empty();
    let b = s.add_atom("B", [0.; 3], None);
    for i in 0..3 {
        let angle = f64::from(i) * std::f64::consts::TAU / 3.;
        s.add_atom("F", [1.3 * angle.cos(), 1.3 * angle.sin(), 0.], Some(b));
    }
    s.rotate_atoms(&[0, 1, 2, 3], [3., 2., -1.], 23.);
    assert_eq!(s.detect_point_group(0.05), "D3h");
    s.atoms[1].xyz[0] += 0.08;
    assert_eq!(s.detect_point_group(0.18), "D3h");
    assert_eq!(s.symmetrize(0.18), "D3h");
    assert_eq!(s.detect_point_group(1e-8), "D3h");
}
