use super::*;
use crate::models3d::{ForceField, Placed};

fn system_with_ligands(bridging: bool, names: [&str; 2]) -> (Document, Model3d) {
    let mut doc = Document::default();
    let metals = [
        doc.add_atom("Ru", Point::new(-67., 0.)),
        doc.add_atom("Ru", Point::new(67., 0.)),
    ];
    let mut xyz = HashMap::new();
    xyz.insert(metals[0], [0., 0., -1.2]);
    xyz.insert(metals[1], [0., 0., 1.2]);
    let mut anchors = Vec::new();
    for ((side, metal), name) in [-1_f32, 1.].into_iter().zip(metals).zip(names) {
        let anchor = doc.add_atom("C", Point::new(side * 153., 0.));
        doc.add_bond(anchor, metal, 1, "plain");
        doc = crate::ligands::replace(&doc, anchor, name).unwrap();
        let ring = doc.atom(anchor).unwrap().centroid.clone();
        for (i, &id) in ring.iter().enumerate() {
            let angle = i as f32 * std::f32::consts::TAU / 5.;
            xyz.insert(id, [1.22 * angle.cos(), 1.22 * angle.sin(), side * 3.]);
            if name == "Cp*" {
                let methyl = doc
                    .bonds
                    .iter()
                    .find_map(|b| {
                        let other = if b.a == id {
                            b.b
                        } else if b.b == id {
                            b.a
                        } else {
                            return None;
                        };
                        (!ring.contains(&other) && other != anchor).then_some(other)
                    })
                    .unwrap();
                xyz.insert(methyl, [2.7 * angle.cos(), 2.7 * angle.sin(), side * 3.]);
            }
        }
        anchors.push(anchor);
    }
    doc.abbreviations.clear();
    for (i, p) in if bridging {
        vec![
            [0.9, 0.9, 0.],
            [-0.9, 0.9, 0.],
            [-0.9, -0.9, 0.],
            [0.9, -0.9, 0.],
        ]
    } else {
        vec![
            [1.5, 0., -0.6],
            [0., 1.2, 0.],
            [-1.5, 0., 0.6],
            [0., -1.2, 0.],
        ]
    }
    .into_iter()
    .enumerate()
    {
        let id = doc.add_atom("H", Point::new(i as f32, 0.));
        xyz.insert(id, p);
        for (index, metal) in metals.iter().enumerate() {
            if bridging || i % 2 == 1 || index == i / 2 {
                doc.add_bond(*metal, id, 1, "plain");
            }
        }
    }
    let placed = doc
        .atoms
        .iter()
        .filter_map(|atom| {
            Some(Placed {
                id: atom.id,
                xyz: *xyz.get(&atom.id)?,
            })
        })
        .collect();
    let mut model =
        Model3d::new(&doc, placed, vec![], ForceField::default()).with_cell(&doc, None, vec![]);
    model.linked_atoms.extend(anchors);
    doc.models.push(model.clone());
    crate::models3d::require_version(&mut doc);
    doc.validate().unwrap();
    (doc, model)
}

fn system(bridging: bool) -> (Document, Model3d) {
    system_with_ligands(bridging, ["Cp*"; 2])
}

#[test]
fn haptic_stereo_check_accepts_projection_marks_and_retains_annotation_guards() {
    for bridging in [true, false] {
        let (mut doc, model) = system(bridging);
        assert!(lay_out_coordination_diagram(&mut doc, &model));
        let metal = doc
            .atoms
            .iter()
            .find(|atom| atom.element == "Ru")
            .unwrap()
            .id;
        let launch = crate::science::launch(&doc, metal, 0, 1).unwrap();
        assert_eq!(
            crate::science::stereo_changes(&doc, &launch.atoms, &launch.frame).unwrap(),
            vec![]
        );
        let topology = recognize(&doc, &model).unwrap();
        let ring = &topology.ligands[0].ring;
        let edge = doc
            .bonds
            .iter()
            .position(|bond| ring.contains(&bond.a) && ring.contains(&bond.b))
            .unwrap();
        for annotation in 0..6 {
            let mut annotated = doc.clone();
            match annotation {
                0 => {
                    annotated.bonds[edge].projection = false;
                    annotated.bonds[edge].display = "wedge".into();
                }
                1 => {
                    annotated.atom_mut(ring[0]).unwrap().stereo =
                        Some(crate::document::AtomStereo {
                            winding: "CW".into(),
                            neighbors: ring[1..].to_vec(),
                        });
                }
                2 => {
                    annotated.atom_mut(ring[0]).unwrap().stereo_group =
                        Some(crate::stereo_groups::StereoGroup {
                            kind: crate::stereo_groups::Kind::And,
                            number: 1,
                        });
                }
                3 => {
                    annotated.bonds[edge].stereo = Some("atrop_cw".into());
                    annotated.bonds[edge].stereo_atoms = ring[2..4].to_vec();
                }
                4 => {
                    annotated.bonds[edge].order = 2;
                    annotated.bonds[edge].stereo_authoritative = true;
                }
                5 => {
                    annotated.bonds[edge].projection = false;
                    annotated.bonds[edge].display = "plain".into();
                    annotated.bonds[edge].secondary_display = Some("wedge".into());
                }
                _ => unreachable!(),
            }
            assert!(
                crate::science::stereo_changes(&annotated, &launch.atoms, &launch.frame).is_err(),
                "stereo annotation {annotation} must keep the conservative review path"
            );
        }
    }
}

#[test]
fn swapping_fixed_haptic_ring_members_marks_generated_geometry_stale() {
    let (mut doc, model) = system(true);
    let mut generated = Model3d::new(
        &doc,
        model.atoms.clone(),
        model.hydrogens.clone(),
        ForceField::default(),
    );
    generated.linked_atoms = generated.chemistry_ids(&doc);
    doc.models[0] = generated;
    assert!(!doc.models[0].is_stale(&doc));
    let topology = recognize(&doc, &model).unwrap();
    let [first, second] = topology.ligands.map(|ligand| ligand.anchor);
    let first_targets = doc.atom(first).unwrap().centroid.clone();
    let second_targets = doc.atom(second).unwrap().centroid.clone();
    doc.atom_mut(first).unwrap().centroid = second_targets;
    doc.atom_mut(second).unwrap().centroid = first_targets;
    assert!(doc.models[0].is_stale(&doc));
}

fn check_uniform_projection(doc: &Document, model: &Model3d) {
    let scale = doc.drawing_style.bond_length_world / 1.54;
    let physical: HashMap<_, _> = super::super::viewed(doc, model).into_iter().collect();
    let diagram = recognize(doc, model).unwrap();
    for (i, a) in model.atoms.iter().enumerate() {
        for b in model.atoms.iter().skip(i + 1) {
            let (p, q) = (doc.atom(a.id).unwrap(), doc.atom(b.id).unwrap());
            let expected_delta = sub(physical[&a.id], physical[&b.id]);
            let expected = dot(expected_delta, expected_delta) * scale * scale;
            let projected = p.position.distance(q.position).powi(2) + (p.depth - q.depth).powi(2);
            assert!(
                (projected - expected).abs() < expected * 2e-5 + 0.002,
                "all coordinates must share the standard C--C factor: {} {} {projected} {expected}",
                a.id,
                b.id
            );
        }
    }
    for ligand in &diagram.ligands {
        for (&carbon, &methyl) in ligand.ring.iter().zip(&ligand.methyls) {
            let delta = sub(physical[&carbon], physical[&methyl]);
            let target = dot(delta, delta).sqrt() * scale;
            let actual = doc
                .atom(carbon)
                .unwrap()
                .position
                .distance(doc.atom(methyl).unwrap().position);
            assert!(
                actual <= target + 0.001,
                "orthographic shortening must be retained"
            );
        }
    }
}

#[test]
fn uniform_physical_projection_preserves_geometry_topology_and_document_style() {
    for bridging in [true, false] {
        let (mut doc, model) = system(bridging);
        let a = doc.add_atom("C", Point::new(1000., 1000.));
        let b = doc.add_atom("O", Point::new(1042., 1000.));
        doc.add_bond(a, b, 2, "plain");
        let before = doc.clone();
        assert!(can_draw_coordination_diagram(&doc, &model));
        assert!(lay_out_coordination_diagram(&mut doc, &model));
        doc.validate().unwrap();
        assert_eq!(doc.models, before.models);
        assert_eq!(doc.drawing_style, before.drawing_style);
        assert_eq!(doc.atom(a), before.atom(a));
        assert_eq!(doc.atom(b), before.atom(b));
        assert_eq!(doc.bonds.last(), before.bonds.last());
        assert_eq!(
            doc.bonds
                .iter()
                .map(|b| (b.a, b.b, b.order))
                .collect::<Vec<_>>(),
            before
                .bonds
                .iter()
                .map(|b| (b.a, b.b, b.order))
                .collect::<Vec<_>>()
        );
        assert!(doc.depth_appearance.is_empty());
        check_uniform_projection(&doc, &model);
    }
}

#[test]
fn rotated_and_reordered_inputs_keep_their_physical_identity_and_hydride_roles() {
    for bridging in [true, false] {
        for reverse in [false, true] {
            let (mut doc, mut model) = system(bridging);
            let rotation = crate::models3d::turn([1., 0., 0., 0.], 73., -42., false);
            for atom in &mut model.atoms {
                atom.xyz = super::super::rotate(rotation, atom.xyz);
            }
            if reverse {
                doc.atoms.reverse();
                doc.bonds.reverse();
                model.atoms.reverse();
                model.linked_atoms.reverse();
            }
            doc.models[0] = model.clone();
            let before = doc.clone();
            assert!(lay_out_coordination_diagram(&mut doc, &model));
            assert_eq!(doc.models, before.models);
            assert_eq!(
                doc.bonds
                    .iter()
                    .map(|b| (b.a, b.b, b.order))
                    .collect::<Vec<_>>(),
                before
                    .bonds
                    .iter()
                    .map(|b| (b.a, b.b, b.order))
                    .collect::<Vec<_>>()
            );
            check_uniform_projection(&doc, &model);
            let diagram = recognize(&doc, &model).unwrap();
            assert_eq!(diagram.bridges.len(), if bridging { 4 } else { 2 });
            assert_eq!(
                diagram.terminals.iter().map(Vec::len).sum::<usize>(),
                if bridging { 0 } else { 2 }
            );
        }
    }
}

#[test]
fn unsupported_connectivity_is_rejected_without_any_edit() {
    let (doc, model) = system(true);
    for kind in 0..4 {
        let mut invalid = doc.clone();
        match kind {
            0 => {
                invalid
                    .atoms
                    .iter_mut()
                    .find(|a| a.attachment.is_some())
                    .unwrap()
                    .centroid
                    .pop();
            }
            1 => {
                let h = invalid.atoms.iter().find(|a| a.element == "H").unwrap().id;
                invalid.bonds.retain(|b| b.a != h && b.b != h);
            }
            2 => {
                invalid
                    .atoms
                    .iter_mut()
                    .find(|a| a.element == "C")
                    .unwrap()
                    .element = "N".into();
            }
            3 => {
                invalid
                    .bonds
                    .iter_mut()
                    .find(|b| {
                        invalid
                            .atoms
                            .iter()
                            .any(|a| a.element == "H" && (a.id == b.a || a.id == b.b))
                    })
                    .unwrap()
                    .order = 2;
            }
            _ => unreachable!(),
        }
        let before = invalid.clone();
        assert!(!can_draw_coordination_diagram(&invalid, &model));
        assert!(!lay_out_coordination_diagram(&mut invalid, &model));
        assert_eq!(invalid, before);
    }
}

#[test]
fn cp_and_cp_star_use_custom_theme_scale_without_modifying_the_physical_frame() {
    for names in [["Cp"; 2], ["Cp*"; 2], ["Cp", "Cp*"]] {
        for bridging in [true, false] {
            for points in [14.4, 19.2, 28.8] {
                let (mut doc, model) = system_with_ligands(bridging, names);
                doc.drawing_style.set_bond_length(points);
                let before = doc.models.clone();
                assert!(lay_out_coordination_diagram(&mut doc, &model));
                assert_eq!(doc.models, before);
                check_uniform_projection(&doc, &model);
                doc.validate().unwrap();
            }
        }
    }
}

#[test]
fn coincident_metals_are_rejected_without_partial_drawing_changes() {
    let (mut doc, mut model) = system(true);
    let diagram = recognize(&doc, &model).unwrap();
    for atom in &mut model.atoms {
        if diagram.metals.contains(&atom.id) {
            atom.xyz = [0.; 3];
        }
    }
    doc.models[0] = model.clone();
    let before = doc.clone();
    assert!(!lay_out_coordination_diagram(&mut doc, &model));
    assert_eq!(doc, before);
}

#[test]
fn unobscured_view_selection_matches_actual_renderer_clipping() {
    for bridging in [true, false] {
        let (mut doc, model) = system(bridging);
        let diagram = recognize(&doc, &model).unwrap();
        let selected = projection(&doc, &model, &diagram).unwrap();
        assert_eq!(selected.score.0, 0, "glyph/stroke overlaps must be avoided");
        assert!(lay_out_coordination_diagram(&mut doc, &model));
        doc.models[0].display = super::super::Display::TwoD;
        let mut visible = 0;
        let mut practical = 0;
        let mut total = 0;
        for bond in &doc.bonds {
            if diagram.bridges.contains(&bond.a)
                || diagram.bridges.contains(&bond.b)
                || diagram
                    .terminals
                    .iter()
                    .flatten()
                    .any(|id| *id == bond.a || *id == bond.b)
            {
                total += 1;
                if let Some((a, b)) = crate::scene::bond_segment(&doc, bond, None) {
                    visible += 1;
                    practical +=
                        usize::from(a.distance(b) + 0.001 >= doc.drawing_style.line_width() * 2.);
                }
            }
        }
        assert!(visible >= practical);
        assert_eq!(
            practical,
            total - selected.score.1,
            "scorer must match the actual renderer clipping"
        );
        check_uniform_projection(&doc, &model);
    }
}

#[test]
fn native_2d_tilt_refreshes_complete_ligand_outlines_without_changing_chemistry() {
    // The source Cp* helper already uses a valid Kekule ring. Also exercise
    // all-single imported distance graphs and aromatic-order ring notation.
    for ring_order in [None, Some(1), Some(4)] {
        let (mut doc, original_model) = system(true);
        let original_diagram = recognize(&doc, &original_model).unwrap();
        for bond in &mut doc.bonds {
            if original_diagram
                .ligands
                .iter()
                .any(|ligand| ligand.ring.contains(&bond.a) && ligand.ring.contains(&bond.b))
            {
                if let Some(order) = ring_order {
                    bond.order = order;
                }
                bond.stereo_authoritative = bond.order == 2;
            }
        }
        if ring_order == Some(4) {
            for atom in &mut doc.atoms {
                if original_diagram
                    .ligands
                    .iter()
                    .any(|ligand| ligand.ring.contains(&atom.id))
                {
                    atom.aromatic = true;
                }
            }
        }
        let mut model = Model3d::new(
            &doc,
            original_model.atoms.clone(),
            vec![],
            ForceField::default(),
        )
        .with_cell(&doc, None, vec![]);
        model.linked_atoms = original_model.linked_atoms;
        model.display = super::super::Display::TwoD;
        doc.models[0] = model.clone();
        let scientific = doc.models.clone();
        assert!(lay_out_coordination_diagram(&mut doc, &model));
        let diagram = recognize(&doc, &model).unwrap();
        let ring_edges: HashSet<_> = diagram
            .ligands
            .iter()
            .flat_map(|ligand| {
                ligand
                    .ring
                    .iter()
                    .zip(ligand.ring.iter().cycle().skip(1))
                    .map(|(&a, &b)| (a.min(b), a.max(b)))
            })
            .collect();
        for bond in &doc.bonds {
            assert_eq!(
                bond.projection,
                ring_edges.contains(&(bond.a.min(bond.b), bond.a.max(bond.b)))
            );
            bond.validate_appearance().unwrap();
        }
        let chemical_bonds: HashMap<_, _> = doc
            .bonds
            .iter()
            .map(|bond| {
                (
                    (bond.a.min(bond.b), bond.a.max(bond.b)),
                    (
                        bond.order,
                        bond.stereo.clone(),
                        bond.stereo_atoms.clone(),
                        bond.stereo_authoritative,
                    ),
                )
            })
            .collect();
        let before = doc.clone();
        // Native save/reopen must retain plain rear edges as part of the same
        // projection outline, rather than relying on transient layout state.
        doc = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        let ids: Vec<_> = diagram.ids.iter().copied().collect();
        for degrees in [180., -180.] {
            crate::projection::tilt(&mut doc, &ids, degrees, true);
            for ligand in &diagram.ligands {
                let mean = ligand
                    .ring
                    .iter()
                    .map(|id| doc.atom(*id).unwrap().depth)
                    .sum::<f32>()
                    / 5.;
                for bond in doc
                    .bonds
                    .iter()
                    .filter(|bond| ligand.ring.contains(&bond.a) && ligand.ring.contains(&bond.b))
                {
                    assert!(bond.projection);
                    let (a, b) = (
                        doc.atom(bond.a).unwrap().depth - mean,
                        doc.atom(bond.b).unwrap().depth - mean,
                    );
                    let expected = if bond.order == 2 {
                        if (a + b) / 2. > 0.01 { "bold" } else { "plain" }
                    } else if (a > 0.01) == (b > 0.01) {
                        if a > 0.01 { "bold" } else { "plain" }
                    } else {
                        "wedge"
                    };
                    assert_eq!(
                        bond.display, expected,
                        "complete ring must use its own near/far plane"
                    );
                    if bond.order == 2 {
                        assert_eq!(bond.secondary_display.as_deref(), Some("plain"));
                    }
                    bond.validate_appearance().unwrap();
                }
            }
            assert_eq!(doc.models, scientific);
            assert_eq!(
                doc.bonds
                    .iter()
                    .map(|bond| (
                        (bond.a.min(bond.b), bond.a.max(bond.b)),
                        (
                            bond.order,
                            bond.stereo.clone(),
                            bond.stereo_atoms.clone(),
                            bond.stereo_authoritative
                        )
                    ))
                    .collect::<HashMap<_, _>>(),
                chemical_bonds
            );
            assert!(
                doc.atoms
                    .iter()
                    .all(|atom| atom.stereo.is_none() && atom.stereo_group.is_none())
            );
            doc.validate().unwrap();
        }
        for atom in &before.atoms {
            let after = doc.atom(atom.id).unwrap();
            assert!(after.position.distance(atom.position) < 0.001);
            assert!((after.depth - atom.depth).abs() < 0.001);
        }
    }
}
