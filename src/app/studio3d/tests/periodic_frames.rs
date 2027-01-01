use super::super::{
    Action, handle_studio_local_action,
    structure::{Bond3, ImageBond},
};
use super::{ComputeConfig, ComputeTask, Lattice, Structure, run_local_calculation};
use crate::app::App;
use reshiki::document::{Document, Point};
use reshiki::models3d::{Crossing, ForceField, Model3d, Placed};

fn boundary_pair(x: f32, y: f32) -> Structure {
    let mut doc = Document::default();
    let atoms = [x, y].map(|position| Placed {
        id: doc.add_atom("C", Point::new(position, 0.)),
        xyz: [position, 0., 0.],
    });
    let cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.)
        .unwrap()
        .to_cell(vec![Crossing {
            order: 1,
            a: atoms[0].id,
            b: atoms[1].id,
            image: [-1, 0, 0],
        }]);
    let model = Model3d::new(&doc, atoms.into(), vec![], ForceField::Mmff94s).with_cell(
        &doc,
        Some(cell),
        vec![],
    );
    doc.models.push(model);
    Structure::from_document_model(&doc, 0).unwrap()
}

#[test]
fn rotating_a_wrapped_selection_preserves_the_bond_and_undo_restores_its_images() {
    for inferred in [false, true] {
        let mut s = boundary_pair(0.7, 9.3);
        if inferred {
            s.detect_bonds();
            assert!(s.crossings.is_none());
        }
        let mut tab = super::Studio::new(None, s.clone(), None, None, [1; 3]);
        tab.selection = vec![0, 1];
        handle_studio_local_action(&mut tab, Action::RotateSelection(true));
        let rotated = &tab.structure;
        assert!((rotated.measure_distance(0, 1).unwrap() - 1.4).abs() < 1e-6);
        let dy = 0.7 * 15_f64.to_radians().sin();
        assert!((rotated.atoms[0].xyz[1] - dy).abs() < 1e-6);
        assert!((rotated.atoms[1].xyz[1] + dy).abs() < 1e-6);
        assert_eq!(rotated.crossings.as_ref().unwrap()[0].image, [-1, 0, 0]);
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, s);
    }
}

fn drag_group(tab: &mut super::Studio, index: usize, dz: f64) {
    use super::super::ViewportEvent;
    for event in [
        ViewportEvent::BeginAtomDrag { index, frame: None },
        ViewportEvent::DragAtom {
            index,
            delta_world: [0., 0., dz],
        },
        ViewportEvent::EndAtomDrag,
    ] {
        handle_studio_local_action(tab, Action::Viewport(event));
    }
}

#[test]
fn a_frozen_co_member_blocks_the_group_but_not_a_whole_slab_drag() {
    let mut slab = Structure::preset(super::Preset::Pt111Slab);
    slab.atoms[12].frozen = true;
    let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
    tab.selection = vec![12, 13];
    tab.compute_job.start();
    drag_group(&mut tab, 13, 0.25);
    assert_eq!(tab.structure, slab);
    assert!(tab.status.contains("frozen") && tab.compute_job.running());
    assert!(!tab.can_undo() && !tab.is_dirty() && tab.dragging_snapshot.is_none());

    tab.structure.atoms[12].frozen = false;
    slab.atoms[12].frozen = false;
    handle_studio_local_action(&mut tab, Action::SelectAllAtoms);
    drag_group(&mut tab, 8, 0.25);
    for (before, after) in slab.atoms.iter().zip(&tab.structure.atoms) {
        let dz = if before.frozen { 0. } else { 0.25 };
        assert_eq!(after.xyz[2], before.xyz[2] + dz);
    }
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, slab);
    assert!(!tab.can_undo() && tab.can_redo() && !tab.is_dirty());
}

#[test]
fn dragging_and_stepping_a_placed_group_share_surface_clearance_and_undo() {
    let slab = Structure::preset(super::Preset::Pt111Slab);
    let mut tab = super::Studio::new(None, slab, None, None, [1; 3]);
    let mut co = Structure::empty();
    co.add_atom("C", [0.; 3], None);
    co.add_atom("O", [0., 0., 1.19], Some(0));
    let group = co.copy_surface_cluster(&[]).unwrap();
    let mut base = tab.structure.atoms[10].xyz;
    base[2] += 1.91;
    let selected = tab
        .try_edit(|s| s.place_cluster_at_position(&group, base, 0., 0.))
        .unwrap();
    tab.selection = selected;
    tab.sterimol_axis = Some((14, 15));
    let before = tab.structure.clone();
    let state = tab.state_id;
    drag_group(&mut tab, 14, 0.3);
    assert_eq!(tab.undo_stack.len(), 2);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, before);
    assert!(tab.can_redo());

    // The neighboring CO is closer than the separate-adsorbate minimum.
    handle_studio_local_action(
        &mut tab,
        Action::SetTransformAxis(super::super::TransformAxis::X),
    );
    handle_studio_local_action(&mut tab, Action::SetTransformStep("0.85".into()));
    handle_studio_local_action(&mut tab, Action::MoveSelection(true));
    assert!(tab.status.contains("overlap"), "{}", tab.status);
    // At 1.46 Å the Pt–C gap passes the ordinary severe-clash check but
    // violates the surface-placement threshold (0.72 × 2.12 Å).
    handle_studio_local_action(
        &mut tab,
        Action::SetTransformAxis(super::super::TransformAxis::Z),
    );
    handle_studio_local_action(&mut tab, Action::SetTransformStep("0.45".into()));
    handle_studio_local_action(&mut tab, Action::MoveSelection(false));
    assert!(tab.status.contains("overlap"), "{}", tab.status);
    drag_group(&mut tab, 14, -0.45);
    assert!(tab.status.contains("overlap"), "{}", tab.status);
    assert_eq!(tab.structure, before);
    assert_eq!(tab.sterimol_axis, Some((14, 15)));
    assert_eq!(tab.state_id, state);
    assert_eq!(tab.undo_stack.len(), 1);
    assert!(tab.can_redo());
    handle_studio_local_action(&mut tab, Action::Redo);
    for i in [14, 15] {
        assert_eq!(tab.structure.atoms[i].xyz[2], before.atoms[i].xyz[2] + 0.3);
    }
}

#[test]
fn a_rotated_unbonded_pt_pair_cannot_touch_its_periodic_copy() {
    use super::super::TransformAxis;
    let mut slab = Structure::preset(super::Preset::Pt111Slab);
    slab.delete_atoms(&[12, 13]);
    let mut pt = Structure::empty();
    pt.add_atom("Pt", [0.; 3], None);
    pt.add_atom("Pt", [2.775, 0., 0.], None);
    let group = pt.copy_surface_cluster(&[]).unwrap();
    let mut base = slab.atoms[8].xyz;
    base[2] += 3.;
    assert!(
        slab.cluster_positions(&group, base, 0., 0.)
            .unwrap_err()
            .contains("periodic copy")
    );
    let selected = slab
        .place_cluster_at_position(&group, base, 0., 30.)
        .unwrap();
    let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
    tab.selection = selected;
    handle_studio_local_action(&mut tab, Action::SetTransformAxis(TransformAxis::Normal));
    handle_studio_local_action(&mut tab, Action::SetTransformAngle("30".into()));
    handle_studio_local_action(&mut tab, Action::RotateSelection(false));
    assert!(tab.status.contains("periodic copy"), "{}", tab.status);
    assert_eq!(tab.structure, slab);
    assert!(!tab.can_undo() && !tab.is_dirty());

    // An unmarked pair follows ordinary editing rules. A pre-existing
    // contact may be improved even before the group is completely clear.
    for atom in &mut tab.structure.atoms[12..] {
        atom.adsorbate = false;
    }
    handle_studio_local_action(&mut tab, Action::RotateSelection(false));
    assert!(tab.can_undo());
    for atom in &mut tab.structure.atoms[12..] {
        atom.adsorbate = true;
    }
    handle_studio_local_action(&mut tab, Action::SetTransformAngle("8".into()));
    handle_studio_local_action(&mut tab, Action::RotateSelection(true));
    assert_eq!(tab.undo_stack.len(), 2);
    handle_studio_local_action(&mut tab, Action::RotateSelection(false));
    assert!(tab.status.contains("periodic copy"), "{}", tab.status);
    assert_eq!(tab.undo_stack.len(), 2);
}

#[test]
fn rotating_an_extended_network_preserves_redo_and_active_jobs() {
    let mut s = boundary_pair(0., 1.4);
    s.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
    s.detect_bonds();
    let mut tab = super::Studio::new(None, s.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::CenterStructure);
    handle_studio_local_action(&mut tab, Action::Undo);
    tab.selection = vec![0, 1];
    tab.compute_job.start();
    handle_studio_local_action(&mut tab, Action::RotateSelection(true));
    assert_eq!(tab.structure, s);
    assert!(tab.can_redo() && !tab.can_undo() && tab.compute_job.running());
    assert!(tab.status.contains("extended"), "{}", tab.status);
}

#[test]
fn imported_boundary_spring_matches_direct_forces_and_local_relaxation() {
    let s = boundary_pair(0.7, 9.3);
    assert!(s.bonds.is_empty());
    let mut direct = s.clone();
    direct.crossings.as_mut().unwrap().clear();
    direct.atoms[1].xyz[0] -= 10.;
    direct.set_bond_order(0, 1, 1);
    let config = ComputeConfig {
        task: ComputeTask::GeometryOpt,
        ..Default::default()
    };
    let periodic = run_local_calculation(&s, &config);
    let reference = run_local_calculation(&direct, &config);
    let start = &periodic.frames[0];
    assert!(start.fmax_ev_a.unwrap() > 0.1);
    assert!(periodic.frames.len() > 1);
    assert!(periodic.frames.last().unwrap().energy_ev.unwrap() < start.energy_ev.unwrap());
    assert!((start.energy_ev.unwrap() - reference.frames[0].energy_ev.unwrap()).abs() < 1e-10);
    for (actual, expected) in start
        .forces
        .iter()
        .flatten()
        .zip(reference.frames[0].forces.iter().flatten())
    {
        assert!((actual - expected).abs() < 1e-9);
    }
}

#[test]
fn applying_cell_parameters_preserves_the_edited_network() {
    let mut s = boundary_pair(0.7, 9.3);
    s.set_bond_order(0, 1, 3);
    let a = s.add_atom("C", [1., 4., 0.], None);
    let b = s.add_atom("C", [2.4, 4., 0.], Some(a));
    s.set_bond_order(a, b, 2);
    let c = s.add_atom("C", [3.8, 4., 0.], Some(b));
    s.remove_bond(b, c);
    let mut studio = super::Studio::new(None, s.clone(), None, None, [1; 3]);
    for length in ["10", "12"] {
        studio.cell_inputs[0] = length.into();
        handle_studio_local_action(&mut studio, Action::ApplyCellParameters);
        assert_eq!(studio.structure.crossings, s.crossings);
        assert_eq!(studio.structure.bonds, s.bonds);
    }
    assert!((studio.structure.atoms[a].xyz[0] - 1.2).abs() < 1e-8);
}

#[test]
fn removing_the_vacuum_restores_bulk_cell_relaxation() {
    use super::{InputConfig, InputFormat, Preset, Studio, generate_files};
    let mut slab = Structure::preset(Preset::NaCl);
    slab.cleave_miller_slab(1, 1, 1, 1, 4.).unwrap();
    let mut studio = Studio::new(None, slab, None, None, [1; 3]);
    assert!(studio.structure.is_slab());
    studio.cell_inputs[2] = "3.3".into();
    handle_studio_local_action(&mut studio, Action::ApplyCellParameters);
    assert!(!studio.structure.is_slab());
    let compute = ComputeConfig {
        task: ComputeTask::CellOpt,
        ..Default::default()
    };
    for (format, tag) in [
        (InputFormat::Vasp, "LATTICE_CONSTRAINTS"),
        (InputFormat::QuantumEspresso, "cell_dofree"),
    ] {
        let input = InputConfig {
            format,
            ..Default::default()
        };
        let files = generate_files(&studio.structure, &input, &compute).unwrap();
        assert!(files.iter().all(|file| !file.text.contains(tag)));
    }
}

#[test]
fn slab_vacuum_is_independent_of_origin_and_in_plane_tilt() {
    let mut s = boundary_pair(0.7, 9.3);
    s.cell = Lattice::from_parameters(10., 10., 20., 90., 90., 90.);
    for (a, b) in [(1., 19.), (11., 9.)] {
        s.atoms[0].xyz[2] = a;
        s.atoms[1].xyz[2] = b;
        assert!(s.is_slab());
    }
    // A tilted c vector is long, but the planes are only 10 Å apart.
    s.cell.as_mut().unwrap().vectors[2] = [18., 0., 10.];
    s.atoms[0].xyz[2] = 2.;
    s.atoms[1].xyz[2] = 7.;
    assert!(!s.is_slab());
}

#[test]
fn positioning_pt111_moves_frozen_layers_and_co_without_changing_the_cell() {
    let mut s = Structure::preset(super::Preset::Pt111Slab);
    let before = s.clone();
    let (vacuum, bottom) = s.slab_vacuum().unwrap();
    assert_eq!(bottom, Some(2.));
    let (below, above) = s.position_slab(Some(0.)).unwrap();
    assert_eq!(below, 0.);
    assert!((above - vacuum).abs() < 1e-9);
    assert!((s.atoms[13].xyz[2] + above - 18.).abs() < 1e-9);
    assert_eq!(s.cell, before.cell);
    assert_eq!(s.bonds, before.bonds);
    assert_eq!(s.crossings, before.crossings);
    for (atom, old) in s.atoms.iter().zip(&before.atoms) {
        let mut expected = old.clone();
        expected.xyz[2] -= 2.;
        assert_eq!(atom, &expected);
    }
    let bottom_aligned = s.clone();
    s.position_slab(Some(0.)).unwrap();
    assert_eq!(s, bottom_aligned);
    let (below, above) = s.position_slab(None).unwrap();
    assert!((below - above).abs() < 1e-9);
    assert!((s.atoms[0].xyz[2] - below).abs() < 1e-9);
    assert!((s.atoms[13].xyz[2] + above - 18.).abs() < 1e-9);
    let centered = s.clone();
    s.position_slab(None).unwrap();
    assert_eq!(s, centered);
}

#[test]
fn a_high_pt13_adsorbate_stays_above_pt111_when_positioning_and_adding_vacuum() {
    use super::super::structure::{len3, sub3};

    let mut initial = Structure::preset(super::Preset::Pt111Slab);
    initial.delete_atoms(&[12, 13]); // Remove CO.
    initial.bake_supercell([2, 2, 1]).unwrap();
    initial.position_slab(Some(0.)).unwrap();
    let surface = initial.atoms[8].xyz[2];
    // FCC cuboctahedron: center and the twelve nearest lattice neighbors.
    let d = 2.775 / std::f64::consts::SQRT_2;
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                if matches!(x * x + y * y + z * z, 0 | 2) {
                    let [x, y, z] = [x, y, z].map(|n| f64::from(n) * d);
                    let i = initial.add_atom("Pt", [3. + x, 5. + y, surface + 5. + d + z], None);
                    initial.atoms[i].adsorbate = true;
                }
            }
        }
    }
    assert_eq!(initial.atoms.len(), 48 + 13);
    let free = 18. - (surface + 5. + 2. * d);
    assert!(free < 5.);
    let check = |s: &Structure, bottom: f64| {
        let shift = sub3(s.atoms[0].xyz, initial.atoms[0].xyz);
        assert!((shift[2] - bottom).abs() < 1e-8);
        for (a, b) in s.atoms.iter().zip(&initial.atoms) {
            assert!(len3(sub3(sub3(a.xyz, b.xyz), shift)) < 1e-8);
        }
    };
    // Wrap either the particle or the substrate across a tilted c face.
    for offset in [0., 6., 16.] {
        let mut s = initial.clone();
        if offset != 0. {
            let c = [2., -1., 18.];
            s.cell.as_mut().unwrap().vectors[2] = c;
            let coords: Vec<_> = s
                .atoms
                .iter()
                .map(|a| {
                    let mut p = a.xyz;
                    p[2] += offset;
                    if p[2] >= 18. { sub3(p, c) } else { p }
                })
                .collect();
            s.apply_frame(&coords, None);
        }
        assert!((s.slab_vacuum().unwrap().0 - free).abs() < 1e-8);
        let mut expanded = s.clone();
        s.position_slab(Some(0.)).unwrap();
        check(&s, 0.);
        s.position_slab(None).unwrap();
        check(&s, free / 2.);
        expanded.add_vacuum_slab(2, 8.).unwrap();
        check(&expanded, (free + 8.) / 2.);
    }
}

#[test]
fn adding_vacuum_refuses_to_cut_through_an_adsorbate_bond() {
    let mut slab = Structure::preset(super::Preset::Pt111Slab);
    slab.position_slab(Some(0.)).unwrap();
    slab.store_periodic_bonds();
    // The O is just above the next Pt layer, in a hollow. The apparent
    // vacuum above C would cut the C≡O bond even though neither atom clashes.
    for atom in &mut slab.atoms[12..] {
        atom.xyz[2] += 10.5;
    }
    assert!(slab.atoms[12].xyz[2] < 18. && slab.atoms[13].xyz[2] > 18.);
    let before = slab.clone();
    let reason = slab.add_vacuum_slab(2, 8.).unwrap_err();
    assert!(reason.contains("split an adsorbate"), "{reason}");
    assert_eq!(slab, before);
}

#[test]
fn positioning_refuses_to_split_co_at_the_next_substrate() {
    for stored in [false, true] {
        let mut slab = Structure::preset(super::Preset::Pt111Slab);
        slab.position_slab(Some(0.)).unwrap();
        if stored {
            slab.store_periodic_bonds();
        }
        for atom in &mut slab.atoms[12..] {
            atom.xyz[2] += 10.5;
        }
        // C at 16.942 Å, O at 18.132 Å. Wrapping only O leaves the
        // same blocked cut even when positioning needs no further shifts.
        for wrapped in [false, true] {
            if wrapped {
                slab.wrap_into_cell(slab.cell.unwrap()).unwrap();
            }
            let before = slab.clone();
            assert_eq!(slab.slab_vacuum(), Some((0., None)));
            for gap in [Some(0.), None, Some(0.5)] {
                let reason = slab.position_slab(gap).unwrap_err();
                assert!(reason.contains("split an adsorbate"), "{reason}");
                assert_eq!(slab, before);
            }
        }
    }
}

#[test]
fn adding_vacuum_rejoins_an_adsorbate_wrapped_at_the_old_cell_face() {
    let mut slab = Structure::preset(super::Preset::Pt111Slab);
    slab.cell.as_mut().unwrap().vectors[2] = [1., -0.5, 18.];
    slab.store_periodic_bonds();
    // Translate the whole slab so only O wraps. The real gap is above O.
    for atom in &mut slab.atoms {
        atom.xyz[2] += 9.;
    }
    slab.wrap_into_cell(slab.cell.unwrap()).unwrap();
    assert!(slab.crossings.as_ref().unwrap().contains(&ImageBond {
        a: 12,
        b: 13,
        order: 3,
        image: [0, 0, 1],
    }));
    let mut positioned = slab.clone();
    positioned.position_slab(Some(0.)).unwrap();
    assert!(positioned.bonds.contains(&Bond3::normalized(12, 13, 3)));
    let co = super::super::structure::sub3(positioned.atoms[13].xyz, positioned.atoms[12].xyz);
    for (actual, expected) in co.into_iter().zip([0.03, 0., 1.19]) {
        assert!((actual - expected).abs() < 1e-9);
    }
    slab.add_vacuum_slab(2, 8.).unwrap();
    assert!(slab.bonds.contains(&Bond3::normalized(12, 13, 3)));
    assert!((slab.atoms[13].xyz[2] - slab.atoms[12].xyz[2] - 1.19).abs() < 1e-9);
    assert!((slab.atoms[12].xyz[2] - slab.atoms[8].xyz[2] - 1.91).abs() < 1e-9);
}

#[test]
fn without_a_distinct_substrate_the_widest_gap_still_defines_the_cut() {
    let mut s = Structure::empty();
    s.cell = Lattice::from_parameters(8., 8., 18., 90., 90., 90.);
    for z in [0., 9., 12.] {
        s.add_atom("Pt", [0., 0., z], None);
    }
    for marked in [false, true] {
        for atom in &mut s.atoms {
            atom.adsorbate = marked;
        }
        assert!((s.slab_vacuum().unwrap().0 - 9.).abs() < 1e-8);
    }
}

#[test]
fn slab_gap_is_perpendicular_to_the_faces_and_respects_the_available_space() {
    // The a–b face normal is +x, and c also has in-plane components.
    let mut s = Structure::empty();
    s.cell = Some(Lattice {
        vectors: [[0., 6., 0.], [0., 2., 7.], [16., 3., -2.]],
    });
    s.add_atom("Pt", [4., 2., 1.], None);
    s.add_atom("Pt", [6., 3., 2.], None);
    let (below, above) = s.position_slab(Some(1.25)).unwrap();
    assert!((below - 1.25).abs() < 1e-9 && (above - 12.75).abs() < 1e-9);
    assert_eq!(s.atoms[0].xyz, [1.25, 2., 1.]);
    assert_eq!(s.atoms[1].xyz, [3.25, 3., 2.]);
    let placed = s.clone();
    for gap in [-1., 14.01, f64::NAN] {
        assert!(s.position_slab(Some(gap)).is_err());
        assert_eq!(s, placed);
    }
    assert!(
        Structure::preset(super::Preset::NaCl)
            .position_slab(None)
            .is_err()
    );
}

#[test]
fn positioning_a_wrapped_slab_preserves_bond_orders_and_in_plane_images() {
    let mut s = Structure::empty();
    s.cell = Some(Lattice {
        vectors: [[8., 0., 0.], [0., 7., 0.], [3., -2., 20.]],
    });
    s.add_atom("C", [4., 1., 19.], None);
    s.add_atom("O", [1., 3., 0.25], None);
    s.crossings = Some(vec![
        ImageBond {
            a: 0,
            b: 1,
            image: [0, 0, 1],
            order: 3,
        },
        ImageBond {
            a: 0,
            b: 1,
            image: [1, 0, 1],
            order: 1,
        },
    ]);
    assert_eq!(s.slab_vacuum().unwrap().1, None);
    let (bottom, top) = s.position_slab(Some(0.5)).unwrap();
    assert_eq!((bottom, top), (0.5, 18.25));
    assert_eq!(s.atoms[0].xyz, [4., 1., 0.5]);
    assert_eq!(s.atoms[1].xyz, [4., 1., 1.75]);
    assert_eq!(s.bonds, [Bond3::normalized(0, 1, 3)]);
    assert_eq!(
        s.crossings.as_deref().unwrap(),
        &[ImageBond {
            a: 0,
            b: 1,
            image: [1, 0, 0],
            order: 1,
        }]
    );
    assert_eq!(s.slab_vacuum(), Some((18.75, Some(0.5))));
}

#[test]
fn tilted_slab_pressure_matches_the_energy_derivative_at_fixed_vacuum() {
    let mut s = boundary_pair(0.7, 9.1);
    let mut cell = s.cell.unwrap();
    cell.vectors[2] = [5., 0., 20.];
    s.cell = Some(cell);
    s.atoms[1].xyz[2] = 0.8;
    let config = ComputeConfig {
        task: ComputeTask::CellOpt,
        steps_input: "1".into(),
        ..Default::default()
    };
    let preview = run_local_calculation(&s, &config);
    let strain_energy = |strain: f64| {
        let mut strained = s.clone();
        let mut lat = cell;
        for axis in &mut lat.vectors[..2] {
            *axis = axis.map(|x| x * (1. + strain));
        }
        strained.cell = Some(lat);
        for atom in &mut strained.atoms {
            atom.xyz = lat.cartesian(cell.fractional(atom.xyz).unwrap());
        }
        let sp = ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        };
        run_local_calculation(&strained, &sp).frames[0]
            .energy_ev
            .unwrap()
    };
    let h = 1e-5;
    let slope = (strain_energy(h) - strain_energy(-h)) / (2. * h);
    // The in-plane lattice is 10 × 10 Å, independent of c.
    let expected = -slope * 16.021_766_34 / (2. * 100.);
    let Some(super::super::compute::Pressure::InPlaneNPerM(pressure)) = preview.frames[0].pressure
    else {
        panic!("expected a slab pressure");
    };
    assert!((pressure - expected).abs() < 1e-8);
    assert_eq!(preview.frames[1].cell.unwrap().vectors[2], cell.vectors[2]);
}

#[test]
fn changing_vacuum_does_not_change_local_slab_pressure_or_stopping_step() {
    use super::super::compute::Pressure;
    let run = |height| {
        let mut s = boundary_pair(0.7, 8.8);
        s.cell = Lattice::from_parameters(10., 10., height, 90., 90., 90.);
        for atom in &mut s.atoms {
            atom.frozen = true;
        }
        run_local_calculation(
            &s,
            &ComputeConfig {
                task: ComputeTask::CellOpt,
                steps_input: "150".into(),
                ..Default::default()
            },
        )
    };
    let (short, tall) = (run(15.), run(45.));
    assert!(short.converged && tall.converged);
    assert!(short.frames.len() > 1);
    assert_eq!(short.frames.len(), tall.frames.len());
    for (a, b) in short.frames.iter().zip(&tall.frames) {
        let (Some(Pressure::InPlaneNPerM(p)), Some(Pressure::InPlaneNPerM(q))) =
            (a.pressure, b.pressure)
        else {
            panic!("expected in-plane pressures");
        };
        assert!((p - q).abs() < 1e-9);
    }
}

#[test]
fn local_slab_cell_optimization_keeps_vacuum_and_frozen_fractional_positions() {
    let mut s = boundary_pair(0.7, 8.8);
    let cell = Lattice::from_parameters(10., 10., 20., 90., 90., 90.).unwrap();
    s.cell = Some(cell);
    for atom in &mut s.atoms {
        atom.xyz[2] = 5.;
        atom.frozen = true;
    }
    let result = run_local_calculation(
        &s,
        &ComputeConfig {
            task: ComputeTask::CellOpt,
            ..Default::default()
        },
    );
    let last = result.frames.last().unwrap();
    let relaxed = last.cell.unwrap();
    assert!(relaxed.parameters()[0] < 10.);
    assert_eq!(relaxed.vectors[2], cell.vectors[2]);
    for (atom, &pos) in s.atoms.iter().zip(&last.coords) {
        let before = cell.fractional(atom.xyz).unwrap();
        let after = relaxed.fractional(pos).unwrap();
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() < 1e-9));
    }
}

#[test]
fn molecular_exports_require_frozen_and_scanned_paths_in_one_image() {
    use super::{InputConfig, InputFormat, generate_files};
    use reshiki::qc_input::Job;

    let compute = ComputeConfig::default();
    for format in [InputFormat::Gaussian, InputFormat::Orca] {
        let mut s = boundary_pair(0.7, 9.3);
        let mut input = InputConfig {
            format,
            qc_job: Job::Optimize,
            ..Default::default()
        };
        assert!(s.toggle_internal_freeze(&[0, 1]));
        let error = generate_files(&s, &input, &compute).unwrap_err();
        assert!(error.contains("same periodic image"));
        assert!(s.set_internal_scan(&[0, 1], 3, 0.1));
        input.qc_job = Job::OptFreq;
        let error = generate_files(&s, &input, &compute).unwrap_err();
        assert!(error.contains("same periodic image"));
        input.qc_job = Job::SinglePoint;
        generate_files(&s, &input, &compute).unwrap();
        s.atoms[1].xyz[0] -= 10.;
        input.qc_job = Job::Optimize;
        let files = generate_files(&s, &input, &compute).unwrap();
        if format == InputFormat::Orca {
            assert!(files[0].text.contains("B 0 1 = 1.400, 1.700, 4"));
        }
    }
}

#[test]
fn wrapping_an_asymmetric_chain_keeps_both_neighbors_and_the_same_forces() {
    let mut s = boundary_pair(0., 1.5);
    s.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
    let config = ComputeConfig {
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    // Translate the chain by half a cell and wrap. The nearest neighbor
    // switches from the boundary image to the direct image.
    let mut wrapped = s.clone();
    wrapped.atoms[0].xyz[0] = 1.4;
    wrapped.atoms[1].xyz[0] = 0.1;
    for chain in [&mut s, &mut wrapped] {
        chain.detect_bonds();
        assert_eq!(chain.total_bond_count(), 2);
    }
    let before = run_local_calculation(&s, &config);
    let after = run_local_calculation(&wrapped, &config);
    let a = &before.frames[0];
    let b = &after.frames[0];
    assert!((a.energy_ev.unwrap() - b.energy_ev.unwrap()).abs() < 1e-10);
    assert!(a.fmax_ev_a.unwrap() > 0.1);
    for (f, g) in a.forces.iter().flatten().zip(b.forces.iter().flatten()) {
        assert!((f - g).abs() < 1e-10);
    }
    for chain in [&mut s, &mut wrapped] {
        chain.bake_supercell([2, 1, 1]).unwrap();
        assert_eq!(chain.total_bond_count(), 4);
        let baked = run_local_calculation(chain, &config);
        assert!((baked.frames[0].energy_ev.unwrap() - 2. * a.energy_ev.unwrap()).abs() < 1e-10);
    }
}

#[test]
fn opposite_images_cancel_forces_but_both_contribute_to_strain_energy() {
    let mut s = boundary_pair(0., 1.4);
    s.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
    s.bonds.push(Bond3::normalized(0, 1, 1));
    let config = ComputeConfig {
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    let both = run_local_calculation(&s, &config);
    let mut inferred = s.clone();
    inferred.detect_bonds();
    assert_eq!(inferred.total_bond_count(), 2);
    let preview = run_local_calculation(&inferred, &config);
    assert!(inferred.crossings.is_none());
    assert_eq!(preview.frames[0].forces, both.frames[0].forces);
    assert_eq!(
        preview.frames[0].energy_ev.unwrap(),
        both.frames[0].energy_ev.unwrap()
    );
    let mut duplicate = inferred.clone();
    assert_eq!(duplicate.duplicate_atoms(&[0, 1], [0., 4., 0.]), [2, 3]);
    assert_eq!(duplicate.bonds.len(), 2);
    assert_eq!(duplicate.crossings.unwrap().len(), 2);
    inferred.bake_supercell([2, 1, 1]).unwrap();
    let baked = run_local_calculation(&inferred, &config);
    assert!(
        (baked.frames[0].energy_ev.unwrap() - 2. * preview.frames[0].energy_ev.unwrap()).abs()
            < 1e-7
    );
    s.crossings.as_mut().unwrap().clear();
    let single = run_local_calculation(&s, &config);
    assert!(both.frames[0].fmax_ev_a.unwrap() < 1e-5);
    assert!(single.frames[0].fmax_ev_a.unwrap() > 0.1);
    assert!(
        (both.frames[0].energy_ev.unwrap() - 2. * single.frames[0].energy_ev.unwrap()).abs() < 1e-6
    );
}

#[test]
fn identical_frames_and_revert_keep_view_redo_but_cell_changes_are_edits() {
    let original = boundary_pair(0.7, 9.3);
    let mut tab = super::Studio::new(None, original.clone(), None, None, [1; 3]);
    let mut result = run_local_calculation(
        &original,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    let mut repeated = result.frames[0].clone();
    repeated.cell = None; // Inherit the run's cell.
    let mut strained = result.frames[0].clone();
    strained.cell.as_mut().unwrap().vectors[0][0] += 0.1;
    result.frames.extend([repeated, strained.clone(), strained]);
    tab.compute_result = Some(result);
    tab.compute_source_state_id = Some(tab.geometry_state_id);
    handle_studio_local_action(&mut tab, Action::ToggleShowCell);
    handle_studio_local_action(&mut tab, Action::Undo);
    for index in [0, 1] {
        handle_studio_local_action(&mut tab, Action::ScrubTrajectory(index));
        handle_studio_local_action(&mut tab, Action::ApplyTrajectoryFrame);
        assert_eq!(
            tab.compute_result.as_ref().unwrap().applied_frame,
            Some(index)
        );
        assert!(tab.can_redo() && !tab.can_undo() && !tab.is_dirty());
    }
    handle_studio_local_action(&mut tab, Action::RevertTrajectory);
    assert_eq!(tab.structure, original);
    assert_eq!(tab.compute_result.as_ref().unwrap().applied_frame, None);
    assert!(tab.can_redo() && !tab.can_undo() && !tab.is_dirty());

    for index in [2, 3] {
        handle_studio_local_action(&mut tab, Action::ScrubTrajectory(index));
        handle_studio_local_action(&mut tab, Action::ApplyTrajectoryFrame);
        assert_ne!(tab.structure.cell, original.cell);
        assert_eq!(tab.structure.crossings, original.crossings);
        assert_eq!(tab.undo_stack.len(), 1);
        assert!(!tab.can_redo() && tab.is_dirty());
    }
    handle_studio_local_action(&mut tab, Action::RevertTrajectory);
    assert_eq!(tab.undo_stack.len(), 2);
    assert_eq!(tab.structure, original);
    assert_eq!(tab.compute_source_state_id, Some(tab.geometry_state_id));
}

#[test]
fn trajectory_symmetry_follows_the_original_structure_across_applies() {
    use super::{Preset, Studio, StudioDocument};
    let original = Structure::preset(Preset::NaCl);
    let mut tab = Studio::new(None, original.clone(), None, None, [1; 3]);
    let mut result = run_local_calculation(
        &original,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    let mut displaced = result.frames[0].clone();
    displaced.coords[0][0] += 0.2;
    let mut strained = result.frames[0].clone();
    strained.cell = original.cell;
    strained.cell.as_mut().unwrap().vectors[0][0] += 0.2;
    result.frames.extend([displaced, strained]);
    tab.compute_result = Some(result);
    tab.compute_source_state_id = Some(tab.geometry_state_id);

    for index in [1, 2, 2, 0, 1, 2] {
        handle_studio_local_action(&mut tab, Action::ScrubTrajectory(index));
        handle_studio_local_action(&mut tab, Action::ApplyTrajectoryFrame);
        let expected = if index == 0 {
            original.space_group.as_deref()
        } else {
            Some("P1 (modified)")
        };
        assert_eq!(
            tab.structure.space_group.as_deref(),
            expected,
            "frame {index}"
        );
        let text = StudioDocument::from_studio(&tab).to_json_pretty().unwrap();
        let reopened = StudioDocument::from_json(&text).unwrap();
        assert_eq!(reopened.structure.space_group.as_deref(), expected);
    }
    let applied = tab.structure.clone();
    handle_studio_local_action(&mut tab, Action::RevertTrajectory);
    assert_eq!(tab.structure, original);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, applied);
    handle_studio_local_action(&mut tab, Action::Redo);
    assert_eq!(tab.structure, original);
}

#[test]
fn a_single_pasted_atom_respects_surface_clearance_and_next_slab_on_move_and_drag() {
    use super::super::TransformAxis;
    for (element, height, dz, message) in [
        ("C", 1.91, -0.45_f64, "overlap"),
        ("O", 3.10, 10.5, "next slab"),
    ] {
        let mut slab = Structure::preset(super::Preset::Pt111Slab);
        slab.delete_atoms(&[12, 13]);
        let mut atom = Structure::empty();
        atom.add_atom(element, [0.; 3], None);
        let mut base = slab.atoms[8].xyz;
        base[2] += height;
        let selected = slab
            .place_cluster_at_position(&atom.copy_surface_cluster(&[]).unwrap(), base, 0., 0.)
            .unwrap();
        let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
        tab.selection = selected;
        handle_studio_local_action(&mut tab, Action::SetTransformAxis(TransformAxis::Normal));
        handle_studio_local_action(&mut tab, Action::SetTransformStep(dz.abs().to_string()));
        handle_studio_local_action(&mut tab, Action::MoveSelection(dz > 0.));
        assert!(tab.status.contains(message), "{}", tab.status);
        assert_eq!(tab.structure, slab);
        drag_group(&mut tab, 12, dz);
        assert!(tab.status.contains(message), "{}", tab.status);
        assert_eq!(tab.structure, slab);
        assert!(!tab.can_undo() && !tab.is_dirty());
        drag_group(&mut tab, 12, 0.3);
        assert!(tab.can_undo());
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, slab);
    }
}

#[test]
fn wrapping_disconnected_adsorbates_uses_one_anchor_per_bonded_component() {
    let cell = Lattice::from_parameters(12., 20., 18., 90., 90., 90.).unwrap();
    // The first site of each component anchors it for rotation and copy.
    // A non-anchor may wrap independently because its bond tracks the image.
    for second_molecule in [false, true] {
        let mut slab = Structure::empty();
        slab.add_atom("Pt", [13., 5., 0.], None);
        slab.cell = Some(cell);
        let mut donor = Structure::empty();
        donor.add_atom("C", [-0.6, 5., 2.5], None);
        donor.add_atom("O", [0.6, 5., 2.5], Some(0));
        donor.add_atom("Pt", [4.5, 5., 2.5], None);
        if second_molecule {
            donor.add_atom("O", [4.5, 5., 4.4], Some(2));
        }
        let group = donor.copy_surface_cluster(&[]).unwrap();
        let positions = group.atoms.iter().map(|a| a.xyz).collect();
        let selected = slab.insert_cluster(&group, positions, true).unwrap();
        let before = slab.clone();
        assert!(slab.wrap_into_cell(cell).is_err());
        assert_eq!(slab, before);

        slab.atoms[1].xyz[0] = 0.6;
        slab.atoms[2].xyz[0] = -0.6;
        let original = slab.copy_surface_cluster(&selected).unwrap();
        slab.wrap_into_cell(cell).unwrap();
        assert_eq!(slab.crossings.as_ref().unwrap().len(), 1);
        let copied = slab.copy_surface_cluster(&selected).unwrap();
        // A crossing is enumerated after the direct bonds.
        assert_eq!(copied.bonds.len(), original.bonds.len());
        for bond in &original.bonds {
            assert!(copied.bonds.contains(bond));
        }
        assert_eq!(copied.atoms.len(), original.atoms.len());
        for (a, b) in copied.atoms.iter().zip(&original.atoms) {
            assert_eq!(a.element, b.element);
            for (x, y) in a.xyz.into_iter().zip(b.xyz) {
                assert!((x - y).abs() < 1e-8);
            }
        }

        // Existing image bonds must also connect the fragment on the next wrap.
        for atom in &mut slab.atoms[3..] {
            atom.xyz[0] += 12.;
        }
        let before = slab.clone();
        assert!(slab.wrap_into_cell(cell).is_err());
        assert_eq!(slab, before);
    }
}

#[test]
fn wrap_preserves_a_pasted_unbonded_particle_and_allows_bonded_images() {
    let cell = Lattice::from_parameters(12., 20., 18., 90., 90., 90.).unwrap();
    let mut slab = Structure::empty();
    slab.add_atom("Pt", [13., 5., 0.], None);
    slab.cell = Some(cell);
    let mut pt = Structure::empty();
    pt.add_atom("Pt", [-1.3875, 0., 0.], None);
    pt.add_atom("Pt", [1.3875, 0., 0.], None);
    let particle = pt.copy_surface_cluster(&[]).unwrap();
    let added = slab
        .place_cluster_at_position(&particle, [0., 5., 2.5], 0., 0.)
        .unwrap();
    let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::WrapToCell);
    assert_eq!(tab.structure, slab);
    assert!(!tab.can_undo());
    assert!(tab.status.contains("unbonded"), "{}", tab.status);

    // A common translation is safe. The substrate wraps as usual.
    for &i in &added {
        tab.structure.atoms[i].xyz[0] += 15.;
    }
    let before = tab.structure.clone();
    handle_studio_local_action(&mut tab, Action::WrapToCell);
    for (atom, x) in tab.structure.atoms.iter().zip([1., 1.6125, 4.3875]) {
        assert!((atom.xyz[0] - x).abs() < 1e-8);
    }
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, before);

    slab.bonds.push(Bond3::normalized(added[0], added[1], 1));
    slab.wrap_into_cell(cell).unwrap();
    assert_eq!(slab.crossings.as_ref().unwrap().len(), 1);
    assert!((slab.measure_distance(1, 2).unwrap() - 2.775).abs() < 1e-8);
}

#[test]
fn failed_cluster_copy_reports_when_an_earlier_copy_remains_available() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(super::Preset::Pt111Slab));
    let _ = app.studio3d_action(Action::CopyCluster);
    let tab = app.tab.studio3d.as_mut().unwrap();
    assert!(tab.status.contains("Extract shell"), "{}", tab.status);
    assert!(!tab.status.contains("Previous Studio copy"));
    assert!(app.studio_cluster.is_none());

    tab.selection = vec![12, 13]; // The CO adsorbate is finite.
    let _ = app.studio3d_action(Action::CopyCluster);
    let _ = app.studio3d_action(Action::ClearSelection);
    let _ = app.studio3d_action(Action::CopyCluster);
    let tab = app.tab.studio3d.as_ref().unwrap();
    assert!(tab.status.contains("Extract shell"), "{}", tab.status);
    assert!(
        tab.status.contains("Previous Studio copy kept"),
        "{}",
        tab.status
    );
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::PasteCluster);
    let pasted = &app.tab.studio3d.as_ref().unwrap().structure;
    assert_eq!(pasted.atoms.len(), 2);
    assert_eq!(pasted.atoms[0].element, "C");
    assert_eq!(pasted.atoms[1].element, "O");
}

#[test]
fn copy_cluster_uses_the_compute_frame_and_leaves_the_applied_frame_untouched() {
    use super::super::InspectorPage;

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let tab = app.tab.studio3d.as_mut().unwrap();
    tab.page = InspectorPage::Compute;
    tab.structure = boundary_pair(1.41, 9.99);
    let mut result = run_local_calculation(
        &tab.structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    let mut strained = result.frames[0].clone();
    strained.cell.as_mut().unwrap().vectors[0][0] = 12.;
    strained.coords[1][0] = 0.01;
    let mut preview = result.frames[0].clone();
    preview.cell = None; // Inherit the original 10 Å cell, not the applied 12 Å cell.
    preview.coords[1][0] = 9.94;
    result.frames.extend([strained, preview]);
    tab.compute_result = Some(result);
    tab.compute_source_state_id = Some(tab.geometry_state_id);
    handle_studio_local_action(tab, Action::ScrubTrajectory(1));
    handle_studio_local_action(tab, Action::ApplyTrajectoryFrame);
    handle_studio_local_action(tab, Action::ScrubTrajectory(2));
    let before = tab.structure.clone();
    let history = tab.undo_stack.len();
    let _ = app.studio3d_action(Action::CopyCluster);
    let copied = app.studio_cluster.as_ref().unwrap().0.clone();
    let tab = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(tab.structure, before);
    assert_eq!(tab.undo_stack.len(), history);
    assert_eq!(tab.compute_result.as_ref().unwrap().applied_frame, Some(1));
    tab.compute_source_state_id = None;
    let _ = app.studio3d_action(Action::CopyCluster);
    assert_eq!(app.studio_cluster.as_ref().unwrap().0, copied);
    let tab = app.tab.studio3d.as_mut().unwrap();
    assert!(tab.status.contains("Frame out of date"), "{}", tab.status);
    assert!(
        tab.status.contains("Previous Studio copy kept"),
        "{}",
        tab.status
    );
    tab.compute_source_state_id = Some(tab.geometry_state_id);
    assert_ne!(*copied, before.copy_surface_cluster(&[]).unwrap());
    handle_studio_local_action(tab, Action::ApplyTrajectoryFrame);
    assert_eq!(*copied, tab.structure.copy_surface_cluster(&[]).unwrap());

    handle_studio_local_action(tab, Action::ScrubTrajectory(1));
    tab.page = InspectorPage::Build;
    let _ = app.studio3d_action(Action::CopyCluster);
    assert_eq!(app.studio_cluster.as_ref().unwrap().0, copied);
}

#[test]
fn wrapped_preview_apply_revert_and_drawing_use_the_same_short_bond() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio = app.tab.studio3d.as_mut().unwrap();
    studio.structure = boundary_pair(1.41, 9.99);
    let original = studio.structure.clone();
    let mut result = run_local_calculation(
        &original,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    let mut frame = result.frames[0].clone();
    frame.coords[1][0] = 0.01;
    let (direct, images) =
        studio
            .structure
            .drawing_bonds(frame.cell, |i, _| frame.coords[i], |i| Some(i as u64 + 1));
    assert_eq!(direct.len(), 1);
    assert!(images.is_empty());
    assert_eq!(studio.structure, original);
    result.frames.push(frame);
    result.active_frame = 1;
    studio.compute_result = Some(result);
    studio.compute_source_state_id = Some(studio.geometry_state_id);
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let applied = &app.tab.studio3d.as_ref().unwrap().structure;
    assert!(applied.crossings.as_ref().unwrap().is_empty());
    assert_eq!(applied.bonds.len(), 1);
    assert!((applied.measure_distance(0, 1).unwrap() - 1.4).abs() < 1e-5);
    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, original);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let _ = app.studio3d_action(Action::RevertTrajectory);
    assert_eq!(app.tab.studio3d.as_ref().unwrap().structure, original);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.bonds.len(), 1);
    assert!(doc.models[0].cell.as_ref().unwrap().crossing.is_empty());
}

#[test]
fn strained_frame_translates_each_image_and_preserves_self_neighbors() {
    let mut s = boundary_pair(1.4, 9.99);
    s.crossings.as_mut().unwrap().push(ImageBond {
        order: 1,
        a: 0,
        b: 1,
        image: [-1, 1, 0],
    });
    s.crossings.as_mut().unwrap().push(ImageBond {
        order: 1,
        a: 1,
        b: 1,
        image: [0, 1, 0],
    });
    let cell = Lattice::from_parameters(12., 11., 10., 90., 90., 60.).unwrap();
    let coords = [[1.68, 0., 0.], [0.012, 0., 0.]];
    let (direct, images) = s.drawing_bonds(Some(cell), |i, _| coords[i], |i| Some(i as u64 + 1));
    assert_eq!(direct.len(), 1);
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].image, [0, 1, 0]);
    assert_eq!(images[1].image, [0, 1, 0]);
    s.apply_frame(&coords, Some(cell));
    assert_eq!(s.bonds.len(), 1);
    assert_eq!(s.crossings.as_ref().unwrap().len(), 2);
    assert_eq!(s.crossings.as_ref().unwrap()[0].image, [0, 1, 0]);
    assert_eq!(s.crossings.as_ref().unwrap()[1].image, [0, 1, 0]);
}

#[test]
fn drifting_pair_stays_together_when_only_one_atom_moves_over_half_a_cell() {
    let mut s = boundary_pair(0.7, 9.3);
    // The two sites move +5.1 and +4.9 Å respectively. Only the second wraps.
    s.apply_frame(&[[5.8, 0., 0.], [4.2, 0., 0.]], None);
    assert!(s.crossings.as_ref().unwrap().is_empty());
    assert_eq!(s.bonds.len(), 1);
    assert!((s.measure_distance(0, 1).unwrap() - 1.6).abs() < 1e-9);
}

#[test]
fn coordinate_edits_across_half_a_cell_keep_the_stored_bond_editable() {
    for (start, end, crossing) in [(4.9, "5.1", false), (5.1, "4.9", true)] {
        let mut s = boundary_pair(0., start);
        if !crossing {
            s.crossings.as_mut().unwrap().clear();
            s.bonds.push(Bond3::normalized(0, 1, 1));
        }
        let mut studio = super::Studio::new(None, s, None, None, [1; 3]);
        handle_studio_local_action(&mut studio, Action::SelectAtomFromList(1));
        handle_studio_local_action(&mut studio, Action::SetAtomCoord(0, end.into()));
        handle_studio_local_action(&mut studio, Action::ApplyAtomCoords);
        assert_eq!(
            studio.structure.atoms[1].xyz[0],
            end.parse::<f64>().unwrap()
        );
        studio.selection = vec![1, 0];
        handle_studio_local_action(&mut studio, Action::SetSelectedBond(2));
        assert_eq!(studio.structure.total_bond_count(), 1);
        assert_eq!(studio.structure.bonds.is_empty(), crossing);
        assert_eq!(studio.structure.cycle_bond_order(0, 1), 3);
        handle_studio_local_action(&mut studio, Action::RemoveSelectedBond);
        assert_eq!(studio.structure.total_bond_count(), 0);
        // A new bond uses the closest copy at the updated positions.
        handle_studio_local_action(&mut studio, Action::SetSelectedBond(1));
        assert_eq!(studio.structure.bonds.is_empty(), !crossing);
        assert_eq!(studio.structure.total_bond_count(), 1);
    }
}

#[test]
fn pair_edits_target_only_the_shortest_existing_bond() {
    let mut s = boundary_pair(0., 5.1);
    s.bonds.push(Bond3::normalized(0, 1, 1));
    s.set_bond_order(0, 1, 2);
    assert_eq!(s.bonds[0].order, 1);
    assert_eq!(s.crossings.as_ref().unwrap()[0].order, 2);
    s.atoms[1].xyz[0] = 4.9;
    s.remove_bond(1, 0);
    assert!(s.bonds.is_empty());
    assert_eq!(s.crossings.as_ref().unwrap()[0].order, 2);
    s.remove_bond(0, 1);
    assert_eq!(s.total_bond_count(), 0);
}

#[test]
fn new_bonds_use_the_nearest_copy_even_in_an_imported_network() {
    use super::super::structure::AdsorbateKind;
    let mut s = boundary_pair(0.7, 9.3);
    let a = s.add_atom("C", [0.7, 4., 0.], None);
    let b = s.add_atom("C", [9.3, 4., 0.], None);
    assert_eq!(s.cycle_bond_order(b, a), 1);
    let config = ComputeConfig {
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    let calc = run_local_calculation(&s, &config);
    let frame = &calc.frames[0];
    assert!((frame.forces[0][0] - frame.forces[a][0]).abs() < 1e-5);
    assert!(frame.forces[a][0].abs() < 2.);
    assert_eq!(s.cycle_bond_order(a, b), 2);
    s.set_bond_order(b, a, 3);
    let images = s.crossings.as_ref().unwrap();
    assert!(s.bonds.is_empty());
    assert_eq!(images.len(), 2);
    assert_eq!(
        images[1],
        ImageBond {
            a,
            b,
            image: [-1, 0, 0],
            order: 3
        }
    );
    s.remove_bond(b, a);
    assert_eq!(s.crossings.as_ref().unwrap().len(), 1);

    let pt = s.add_atom("Pt", [9.8, 7., 0.], None);
    let adsorbate = s
        .place_adsorbate_at_position([0.2, 7., 1.8], [0., 0., 1.], AdsorbateKind::Co, 0.)
        .unwrap();
    assert!(s.crossings.as_ref().unwrap().contains(&ImageBond {
        a: pt,
        b: adsorbate[0],
        image: [1, 0, 0],
        order: 1
    }));
    assert!(
        s.bonds
            .iter()
            .any(|edge| edge.connects(adsorbate[0], adsorbate[1]) && edge.order == 3)
    );
}

#[test]
fn legacy_studio_images_default_to_single_and_count_each_bond_once() {
    use super::{Studio, StudioDocument};
    let studio = Studio::new(None, boundary_pair(0.7, 9.3), None, None, [1; 3]);
    let mut doc = serde_json::to_value(StudioDocument::from_studio(&studio)).unwrap();
    doc["structure"]["crossings"] = serde_json::json!([
        {"a": 0, "b": 1, "image": [-1, 0, 0]},
        {"a": 1, "b": 0, "image": [1, 0, 0]}
    ]);
    let restored = StudioDocument::from_json(&doc.to_string())
        .unwrap()
        .structure;
    assert_eq!(restored.total_bond_count(), 1);
    assert_eq!(restored.bond_order_sum(0), 1);
}

#[test]
fn image_limit_blocks_save_but_preserves_the_draft_for_wrap() {
    use super::super::{AdsorbateKind, ViewportEvent};
    use super::StudioDocument;
    use crate::app::{Message, Pending};

    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let id = app.tab.id;
    let studio = app.tab.studio3d.as_mut().unwrap();
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(3., 3., 18., 90., 90., 90.);
    slab.add_atom("Pt", [12.5, 0.5, 3.], None);
    studio.structure = slab;
    studio.adsorbate_kind = AdsorbateKind::Co;
    handle_studio_local_action(studio, Action::ToggleAdsorptionSites);
    let site = studio
        .adsorption_markers()
        .unwrap()
        .iter()
        .position(|s| s.kind == reshiki::materials3d::SurfaceSiteKind::Top && !s.occupied)
        .unwrap();
    handle_studio_local_action(
        studio,
        Action::Viewport(ViewportEvent::ClickAdsorptionSite(site)),
    );
    let contact = |s: &Structure| {
        s.bonded_images()
            .find(|(b, _)| b.a == 0 && b.b == 1)
            .unwrap()
            .1
    };
    assert_eq!(contact(&studio.structure), Some([4, 0, 0]));
    app.pending = Some(Pending::CloseTab(id));
    for message in [Message::Save, Message::SaveAs] {
        let _ = app.studio3d_gate(&message).unwrap();
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(studio.status.contains("Wrap"), "{}", studio.status);
        assert!(studio.is_dirty());
        assert!(!app.file_io.saving && app.pending.is_none());
        assert_eq!(contact(&studio.structure), Some([4, 0, 0]));
    }
    let studio = app.tab.studio3d.as_mut().unwrap();
    let draft = studio.to_recovery_json().unwrap();
    studio.structure = StudioDocument::from_json(&draft).unwrap().structure;
    assert_eq!(contact(&studio.structure), Some([4, 0, 0]));
    handle_studio_local_action(studio, Action::WrapToCell);
    let text = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    let reopened = StudioDocument::from_json(&text).unwrap().structure;
    assert_eq!(contact(&reopened), Some([0; 3]));
    assert!((reopened.measure_distance(0, 1).unwrap() - 1.95).abs() < 1e-8);
    handle_studio_local_action(studio, Action::Undo);
    assert!(
        StudioDocument::from_studio(studio)
            .to_json_pretty()
            .is_err()
    );
}

#[test]
fn image_limit_blocks_new_and_linked_drawings_before_switching_tabs() {
    for linked in [false, true] {
        let (mut app, _) = App::new();
        let drawing = app.tab.id;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let id = app.tab.id;
        let mut pair = boundary_pair(0.7, 9.3);
        pair.set_bond_order(0, 1, 2);
        app.tab.studio3d.as_mut().unwrap().structure = pair;
        if linked {
            let _ = app.studio3d_action(Action::SendTo2d);
            assert_eq!(app.tab.id, drawing);
            app.select_tab(app.tab_index(id).unwrap());
        }
        let drawing_json = |app: &App| {
            app.strip()
                .find(|t| t.id == drawing)
                .unwrap()
                .doc
                .file_json()
                .unwrap()
        };
        let before = drawing_json(&app);
        let studio = app.tab.studio3d.as_mut().unwrap();
        assert_eq!(studio.origin.is_some(), linked);
        studio
            .structure
            .apply_frame(&[[0.7, 0., 0.], [39.3, 0., 0.]], None);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.id, id);
        assert_eq!(app.strip().count(), 2);
        assert_eq!(drawing_json(&app), before);
        assert!(app.tab.studio3d.as_ref().unwrap().status.contains("Wrap"));
        let _ = app.studio3d_action(Action::WrapToCell);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.id, drawing);
        let doc = Document::from_json(&drawing_json(&app)).unwrap();
        assert_eq!(doc.models.len(), 1);
        let restored = Structure::from_document_model(&doc, 0).unwrap();
        assert_eq!(restored.bond_order_sum(0), 2);
    }
}

#[test]
fn image_limit_uses_relative_inferred_offsets_on_each_axis() {
    use super::{Studio, StudioDocument};
    for axis in 0..3 {
        for shift in [-4, -3, 0, 3, 4] {
            let mut s = Structure::empty();
            s.add_atom("C", [41.; 3], None);
            let mut xyz = [41.; 3];
            xyz[axis] += 1.4 + 10. * f64::from(shift);
            s.add_atom("C", xyz, Some(0));
            s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
            assert!(s.crossings.is_none());
            let studio = Studio::new(None, s, None, None, [1; 3]);
            let saved = StudioDocument::from_studio(&studio).to_json_pretty();
            assert_eq!(
                saved.is_ok(),
                (-3..=3).contains(&shift),
                "axis {axis}, shift {shift}"
            );
        }
    }
}

#[test]
fn triple_order_survives_wrapping_studio_and_drawing_files_and_return_to_direct() {
    use super::StudioDocument;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let mut s = boundary_pair(0.7, 9.3);
    let c = s.add_atom("C", [0.4, 4., 0.], None);
    let o = s.add_atom("O", [-0.75, 4., 0.], None);
    s.set_bond_order(c, o, 3);
    let cell = s.cell.unwrap();
    let coords = s.atoms.iter().map(|atom| atom.xyz).collect::<Vec<_>>();
    s.wrap_into_cell(cell).unwrap();
    let triple = ImageBond {
        a: c,
        b: o,
        image: [-1, 0, 0],
        order: 3,
    };
    assert!(s.crossings.as_ref().unwrap().contains(&triple));
    assert_eq!(s.bond_order_sum(c), 3);
    studio.structure = s;
    let text = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    studio.structure = StudioDocument::from_json(&text).unwrap().structure;
    let _ = app.studio3d_action(Action::SendTo2d);
    assert!(!app.error, "{}", app.status);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.file_version(), reshiki::document::CROSSING_BOND_ORDERS);
    let mut restored = Structure::from_document_model(&doc, 0).unwrap();
    assert!(restored.crossings.as_ref().unwrap().contains(&triple));
    restored.apply_frame(&coords, Some(cell));
    assert!(
        restored
            .bonds
            .iter()
            .any(|edge| edge.connects(c, o) && edge.order == 3)
    );
    let mut wrapped = coords.clone();
    wrapped[o][0] += 10.;
    restored.apply_frame(&wrapped, Some(cell));
    assert!(restored.crossings.as_ref().unwrap().contains(&triple));
}

#[test]
fn empty_imported_image_list_survives_save_apply_and_send_without_guessing_neighbors() {
    use super::StudioDocument;
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let mut s = boundary_pair(1.41, 9.99);
    s.add_atom("C", [0.7, 5., 0.], None);
    s.add_atom("C", [9.3, 5., 0.], None);
    let mut coords = s.atoms.iter().map(|a| a.xyz).collect::<Vec<_>>();
    coords[1][0] = 0.01;
    s.apply_frame(&coords, None);
    assert_eq!(s.crossings, Some(vec![]));
    studio.structure = s;
    let text = StudioDocument::from_studio(studio)
        .to_json_pretty()
        .unwrap();
    studio.structure = StudioDocument::from_json(&text).unwrap().structure;
    assert_eq!(studio.structure.total_bond_count(), 1);
    let _ = app.studio3d_action(Action::SendTo2d);
    let doc = Document::from_json(&app.tab.doc.file_json().unwrap()).unwrap();
    assert!(doc.models[0].cell.as_ref().unwrap().crossing.is_empty());
    let mut restored = Structure::from_document_model(&doc, 0).unwrap();
    assert_eq!(restored.crossings, Some(vec![]));
    assert_eq!(restored.total_bond_count(), 1);
    coords[1][0] = 9.99;
    restored.apply_frame(&coords, None);
    assert!(restored.bonds.is_empty());
    assert_eq!(restored.crossings.unwrap().len(), 1);
}

#[test]
fn molecular_mode_unwraps_all_components_and_restores_images_on_undo() {
    let mut crystal = boundary_pair(0.7, 9.3);
    crystal.set_bond_order(0, 1, 3);
    let a = crystal.add_atom("N", [9.5, 5., 0.], None);
    let b = crystal.add_atom("N", [0.6, 5., 0.], None);
    crystal.set_bond_order(a, b, 2);
    for inferred in [false, true] {
        if inferred {
            crystal.crossings = None;
            crystal.bonds = vec![
                Bond3 {
                    a: 0,
                    b: 1,
                    order: 3,
                },
                Bond3 { a, b, order: 2 },
            ];
        }
        let mut tab = super::Studio::new(None, crystal.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SetPeriodic(false));
        let molecule = &tab.structure;
        assert!(molecule.cell.is_none() && molecule.crossings.is_none());
        assert_eq!(molecule.atoms.len(), 4);
        assert_eq!(molecule.atoms[1].source, crystal.atoms[1].source);
        assert_eq!(molecule.bonds.len(), 2);
        assert_eq!(molecule.bond_order_sum(0), 3);
        assert_eq!(molecule.bond_order_sum(a), 2);
        assert!((molecule.measure_distance(0, 1).unwrap() - 1.4).abs() < 1e-6);
        assert!((molecule.measure_distance(a, b).unwrap() - 1.1).abs() < 1e-6);
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, crystal);
    }
}

#[test]
fn molecular_mode_rejects_an_extended_network_without_committing() {
    let crystal = Structure::preset(super::Preset::NaCl);
    let mut tab = super::Studio::new(None, crystal.clone(), None, None, [1; 3]);
    tab.compute_job.start();
    handle_studio_local_action(&mut tab, Action::SetPeriodic(false));
    assert_eq!(tab.structure, crystal);
    assert!(!tab.can_undo() && tab.compute_job.running());
    assert!(tab.status.contains("extended"), "{}", tab.status);
}

#[test]
fn cell_edits_refresh_the_selected_atom_before_setting_a_single_axis() {
    let mut s = boundary_pair(0.7, 9.3);
    s.atoms[0].xyz = [3.123456, 2., 1.000123];
    let mut tab = super::Studio::new(None, s, None, None, [1; 3]);
    tab.selection = vec![0];
    tab.sync_selection_inputs();
    tab.cell_inputs[0] = "20".into();
    handle_studio_local_action(&mut tab, Action::ApplyCellParameters);
    let [x, _, z] = tab.structure.atoms[0].xyz;
    assert_eq!(tab.atom_coord_inputs[0], "6.247");
    handle_studio_local_action(&mut tab, Action::SetAtomCoord(1, "3".into()));
    handle_studio_local_action(&mut tab, Action::ApplyAtomCoords);
    assert_eq!(tab.structure.atoms[0].xyz, [x, 3., z]);
    handle_studio_local_action(&mut tab, Action::SetAtomCoord(0, "22".into()));
    handle_studio_local_action(&mut tab, Action::ApplyAtomCoords);
    for action in [
        Action::WrapToCell,
        Action::CenterStructure,
        Action::AddVacuumSlab,
        Action::SetPeriodic(false),
        Action::SetPeriodic(true),
    ] {
        handle_studio_local_action(&mut tab, action);
        assert_eq!(
            tab.atom_coord_inputs,
            tab.structure.atoms[0].xyz.map(|v| format!("{v:.3}")),
            "{}",
            tab.status
        );
    }
}

#[test]
fn rejected_structure_edits_preserve_redo_and_calculations() {
    use std::sync::atomic::Ordering;
    let mut tab = super::Studio::new(None, boundary_pair(0.7, 9.3), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::CenterStructure);
    let edited = tab.structure.clone();
    handle_studio_local_action(&mut tab, Action::Undo);
    let initial = tab.structure.clone();
    let rev = tab.geometry_state_id;
    tab.compute_result = Some(run_local_calculation(&initial, &ComputeConfig::default()));
    let canceled = tab.compute_job.start().flag;
    tab.selection = vec![0, 1];
    tab.miller_inputs = ["0".into(), "0".into(), "0".into()];
    tab.vacuum_input = "12".into();
    tab.scan_step_size_input = "0".into();
    for action in [
        Action::CleaveMillerSlab,
        Action::BakeSupercell,
        Action::AddInternalScan,
        Action::AddVacuumSlab,
    ] {
        if matches!(action, Action::AddVacuumSlab) {
            tab.vacuum_input = "-1".into();
        }
        handle_studio_local_action(&mut tab, action);
        assert!(tab.can_redo(), "{}", tab.status);
        assert!(!tab.can_undo());
        assert_eq!(tab.geometry_state_id, rev);
        assert_eq!(tab.structure, initial);
        assert!(tab.compute_result.is_some() && tab.compute_job.running());
        assert!(!canceled.load(Ordering::Relaxed));
    }
    for (steps, size) in [("", "0.5"), ("0", "1"), ("10", "bad")] {
        tab.scan_steps_input = steps.into();
        tab.scan_step_size_input = size.into();
        handle_studio_local_action(&mut tab, Action::AddInternalScan);
        assert!(tab.can_redo() && !tab.can_undo());
        assert!(!canceled.load(Ordering::Relaxed));
    }
    handle_studio_local_action(&mut tab, Action::Redo);
    assert_eq!(tab.structure, edited);
    assert!(canceled.load(Ordering::Relaxed));
    assert!(tab.compute_result.is_none());
}

#[test]
fn incomplete_slab_fields_do_not_substitute_a_different_cut() {
    let mut tab = super::Studio::new(
        None,
        Structure::preset(super::Preset::NaCl),
        None,
        None,
        [1; 3],
    );
    let original = tab.structure.clone();
    for (h, layers, vacuum) in [
        ("", "3", "12"),
        ("0", "", "12"),
        ("0", "0", "12"),
        ("0", "2", "NaN"),
        ("0", "2", ""),
        ("0", "2", "-1"),
        ("0", "2", "31"),
        ("0", "13", "12"),
    ] {
        tab.miller_inputs = [h.into(), "1".into(), "0".into()];
        tab.slab_layers_input = layers.into();
        tab.vacuum_input = vacuum.into();
        handle_studio_local_action(&mut tab, Action::CleaveMillerSlab);
        assert!(!tab.can_undo(), "{}", tab.status);
        assert_eq!(tab.structure, original);
    }
    tab.slab_layers_input = "2".into();
    tab.vacuum_input = "12".into();
    handle_studio_local_action(&mut tab, Action::CleaveMillerSlab);
    assert!(tab.structure.is_slab(), "{}", tab.status);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, original);
}

#[test]
fn unchanged_bond_hydrogen_and_wrap_actions_keep_redo_and_active_jobs() {
    use super::Preset;
    let mut saturated = Structure::preset(Preset::Ethanol);
    saturated.detect_bonds();
    let mut periodic = Structure::empty();
    periodic.cell = Lattice::from_parameters(7., 8., 9., 90., 90., 103.);
    periodic.add_atom("C", [1.2345678, 0.654321, 1.23], None);
    periodic.add_atom("C", [2.6, 0.654321, 1.23], Some(0));
    // Editing an inferred bond can materialize image offsets even if the order is unchanged.
    periodic.detect_bonds();
    for (s, actions) in [
        (
            saturated,
            vec![
                Action::AddHydrogens,
                Action::DetectBonds,
                Action::SetSelectedBond(1),
            ],
        ),
        (
            periodic,
            vec![
                Action::WrapToCell,
                Action::RemoveHydrogens,
                Action::SetSelectedBond(1),
            ],
        ),
    ] {
        let mut tab = super::Studio::new(None, s.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::CenterStructure);
        handle_studio_local_action(&mut tab, Action::Undo);
        tab.selection = vec![0, 1];
        tab.compute_job.start();
        for action in actions {
            handle_studio_local_action(&mut tab, action);
            assert!(
                tab.compute_job.running() && tab.can_redo() && !tab.can_undo(),
                "{}",
                tab.status
            );
            assert_eq!(tab.structure, s);
            assert_eq!(tab.selection, [0, 1]);
        }
        handle_studio_local_action(&mut tab, Action::RemoveSelectedBond);
        assert!(tab.can_undo() && !tab.can_redo() && !tab.compute_job.running());
        tab.compute_job.start();
        handle_studio_local_action(&mut tab, Action::RemoveSelectedBond);
        assert!(tab.compute_job.running());
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, s);
    }
}

#[test]
fn invalid_counts_and_interface_gaps_never_apply_a_substitute_value() {
    use super::{Preset, Studio};
    let original = Structure::preset(Preset::Pt111Slab);
    let mut tab = Studio::new(None, original.clone(), None, None, [1; 3]);
    tab.dope_from_input = "Pt".into();
    tab.dope_to_input = "Ni".into();
    tab.interface_top_preset = Preset::Pt111Slab;
    tab.compute_job.start();
    for (field, action, message) in [
        (
            Action::SetDopeCount("".into()),
            Action::ApplyDoping,
            "dopant",
        ),
        (
            Action::SetDopeCount("0".into()),
            Action::ApplyDoping,
            "dopant",
        ),
        (Action::SetDopeCount("13".into()), Action::ApplyDoping, "Pt"),
        (
            Action::SetSolventCount("six".into()),
            Action::PackSolvent,
            "solvent",
        ),
        (
            Action::SetSolventCount("65".into()),
            Action::PackSolvent,
            "solvent",
        ),
        (
            Action::SetInterfaceGap("".into()),
            Action::BuildInterfaceSlab,
            "gap",
        ),
        (
            Action::SetInterfaceGap("NaN".into()),
            Action::BuildInterfaceSlab,
            "gap",
        ),
        (
            Action::SetInterfaceGap("7".into()),
            Action::BuildInterfaceSlab,
            "gap",
        ),
    ] {
        handle_studio_local_action(&mut tab, field);
        handle_studio_local_action(&mut tab, action);
        assert!(
            tab.compute_job.running() && !tab.can_undo() && tab.status.contains(message),
            "{}",
            tab.status
        );
        assert_eq!(tab.structure, original);
    }
}

#[test]
fn defect_tools_validate_the_entire_element_symbol_before_editing() {
    use super::{Preset, Studio};
    let original = Structure::preset(Preset::Pt111Slab);
    let mut tab = Studio::new(None, original.clone(), None, None, [1; 3]);
    tab.compute_job.start();
    for invalid in ["", " * ", "Carbon", "C1", "Xx"] {
        for action in [
            Action::ApplyDoping,
            Action::CreateVacancy,
            Action::InsertInterstitial,
        ] {
            tab.dope_from_input = if matches!(action, Action::ApplyDoping) {
                "Pt".into()
            } else {
                invalid.into()
            };
            tab.dope_to_input = invalid.into();
            tab.interstitial_element_input = invalid.into();
            handle_studio_local_action(&mut tab, action);
            assert!(
                tab.compute_job.running() && !tab.can_undo(),
                "{}",
                tab.status
            );
            assert_eq!(tab.structure, original);
        }
    }
    tab.dope_from_input = " pt ".into();
    tab.dope_to_input = "nI".into();
    handle_studio_local_action(&mut tab, Action::ApplyDoping);
    assert_eq!(
        tab.structure
            .atoms
            .iter()
            .filter(|a| a.element == "Ni")
            .count(),
        1
    );
    assert!(tab.can_undo() && !tab.compute_job.running());
}

#[test]
fn undo_discards_bond_anchor_and_same_element_keeps_redo() {
    use super::super::{Tool, ViewportEvent};
    use super::{Preset, Studio};
    let mut tab = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let click = |index| {
        Action::Viewport(ViewportEvent::ClickAtom {
            index,
            additive: false,
            alt: false,
        })
    };
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
    handle_studio_local_action(&mut tab, Action::DuplicateSelected);
    let last = tab.structure.atoms.len() - 1;
    handle_studio_local_action(&mut tab, Action::SetTool(Tool::Bond));
    handle_studio_local_action(&mut tab, click(last));
    assert_eq!(tab.bond_anchor, Some(last));
    handle_studio_local_action(&mut tab, Action::Undo);
    tab.compute_job.start();
    handle_studio_local_action(&mut tab, click(0));
    assert_eq!(tab.bond_anchor, Some(0));
    handle_studio_local_action(&mut tab, Action::SubstituteSelected("C".into()));
    assert!(tab.compute_job.running() && tab.can_redo());
}

#[test]
fn applying_untouched_cell_preserves_symmetry_precision_and_jobs() {
    use super::{Preset, Studio};
    let s = Structure::preset(Preset::TiO2Rutile);
    let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
    handle_studio_local_action(&mut tab, Action::NudgeSelected([0.2, 0., 0.]));
    handle_studio_local_action(&mut tab, Action::Undo);
    tab.compute_job.start();
    handle_studio_local_action(&mut tab, Action::ApplyCellParameters);
    assert!(
        tab.can_redo() && tab.compute_job.running() && !tab.can_undo(),
        "{}",
        tab.status
    );
    assert_eq!(tab.structure, s);
}

#[test]
fn editing_c_preserves_other_cell_parameters_at_full_precision() {
    use super::{Preset, Studio};
    let mut s = Structure::preset(Preset::NaCl);
    let cell =
        Lattice::from_parameters(3.9045, 4.66339, 8.12345, 89.991, 88.7723, 102.12345).unwrap();
    s.cell = Some(cell);
    let mut tab = Studio::new(None, s, None, None, [1; 3]);
    tab.cell_inputs[2] = "9.1".into();
    handle_studio_local_action(&mut tab, Action::ApplyCellParameters);
    let mut expected = cell.parameters();
    expected[2] = 9.1;
    for (got, want) in tab
        .structure
        .cell
        .unwrap()
        .parameters()
        .into_iter()
        .zip(expected)
    {
        assert!((got - want).abs() < 1e-10, "{got} vs {want}");
    }
}

#[test]
fn site_edits_retire_the_preset_space_group_until_undo() {
    use super::{Preset, Studio, StudioDocument};
    let mut tab = Studio::new(None, Structure::preset(Preset::NaCl), None, None, [1; 3]);
    let group = tab.structure.space_group.clone();
    for edit in [
        Action::NudgeSelected([0.25, 0., 0.]),
        Action::SubstituteSelected("Li".into()),
        Action::DeleteSelected,
    ] {
        handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
        handle_studio_local_action(&mut tab, edit);
        let text = StudioDocument::from_studio(&tab).to_json_pretty().unwrap();
        assert_ne!(
            StudioDocument::from_json(&text)
                .unwrap()
                .structure
                .space_group,
            group
        );
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure.space_group, group);
    }
}

#[test]
fn isotope_density_formula_and_mass_center_follow_xyz_labels() {
    let frame = "2\nLattice=\"3 0 0 0 3 0 0 0 3\"\nD 1 1 1\nD 1.74 1 1\n";
    let (mut s, _) = Structure::parse_multiframe_xyz("heavy.extxyz", &frame.repeat(2))
        .unwrap()
        .unwrap();
    assert!((s.molar_mass() - 4.028204).abs() < 1e-5);
    assert!((s.density_g_cm3().unwrap() - 0.24775).abs() < 0.0001);
    assert_eq!(s.formula_unicode(), "D₂");
    s.cell = None;
    s.display_formula = Some("H₂".into());
    s.atoms[0].isotope = None;
    assert_eq!(s.formula_unicode(), "HD");
    assert!((s.center_of_mass()[0] - 1.4932).abs() < 0.001);
    s.atoms[1].isotope = None;
    assert_eq!(s.formula_unicode(), "H₂");
    assert!((s.molar_mass() - 2.016).abs() < 0.001);
    s.atoms[1].element = "O".into();
    s.atoms[1].isotope = Some(18);
    assert_eq!(s.formula_unicode(), "H¹⁸O");
}

#[test]
fn periodic_frame_displacements_ignore_wrapping_and_homogeneous_strain() {
    let xyz = "2\nLattice=\"5 0 0 0 5 0 0 0 5\"\nH 0.2 0 0\nH 0.94 0 0\n\
               2\nLattice=\"5 0 0 0 5 0 0 0 5\"\nH 5.2 0 0\nH 0.94 0 0\n\
               2\nLattice=\"6 0 0 1 5 0 0 0 5\"\nH 6.24 0 0\nH 2.128 5.2 0\n";
    let (_, frames) = Structure::parse_multiframe_xyz("cell.xyz", xyz)
        .unwrap()
        .unwrap();
    let (rms, max) = frames[1].displacements_from(&frames[0]).unwrap();
    assert!(rms < 1e-10 && max < 1e-10, "{rms}, {max}");
    let (rms, max) = frames[2].displacements_from(&frames[0]).unwrap();
    assert!((rms - 0.02_f64.sqrt()).abs() < 1e-10);
    assert!((max - 0.2).abs() < 1e-10);
}

#[test]
fn slab_gap_edits_are_undoable_and_no_ops_preserve_results_and_redo() {
    use super::super::SlabPosition;
    let source = Structure::preset(super::Preset::Pt111Slab);
    let mut tab = super::Studio::new(None, source.clone(), None, None, [2, 2, 1]);
    tab.selection = vec![0];
    tab.camera.zoom = 4.;
    tab.camera.pan = [-500., 400.];
    let rotation = tab.camera.rotation;
    handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Bottom));
    assert!(tab.is_dirty() && tab.can_undo());
    assert!(tab.structure.atoms[0].frozen);
    assert_eq!(tab.structure.atoms[0].xyz[2], 0.);
    assert_eq!(tab.atom_coord_inputs[2], "0.000");
    assert_eq!(tab.camera.rotation, rotation);
    assert_eq!(tab.camera.zoom, 1.);
    assert_eq!(tab.camera.pan, [0.; 2]);
    assert_eq!(tab.repeat, [2, 2, 1]);
    let aligned = tab.structure.clone();
    handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Center));
    let (total, below) = tab.structure.slab_vacuum().unwrap();
    assert!((below.unwrap() - total / 2.).abs() < 1e-9);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, aligned);
    tab.compute_result = Some(run_local_calculation(
        &aligned,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    ));
    tab.compute_job.start();
    let rev = tab.geometry_state_id;
    handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Bottom));
    assert_eq!(tab.status, "No change");
    for gap in ["", "bad", "-1", "NaN", "inf", "1000", "0.0000000001"] {
        handle_studio_local_action(&mut tab, Action::SetSlabBottomInput(gap.into()));
        handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Custom));
        assert!(
            tab.status.contains("bottom gap") || tab.status == "No change",
            "{}",
            tab.status
        );
        assert!(tab.can_redo() && tab.compute_result.is_some() && tab.compute_job.running());
        assert_eq!(tab.geometry_state_id, rev);
        assert_eq!(tab.structure, aligned);
    }
    handle_studio_local_action(&mut tab, Action::SetSlabBottomInput(" 1.25 ".into()));
    handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Custom));
    assert_eq!(tab.structure.slab_vacuum().unwrap().1, Some(1.25));
    assert!(!tab.can_redo() && tab.compute_result.is_none() && !tab.compute_job.running());
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, aligned);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, source);
    assert!(!tab.is_dirty());
}

#[test]
fn slab_controls_rejoin_periodic_images_and_undo_restores_the_crossing() {
    use super::super::SlabPosition;
    let mut slab = Structure::empty();
    slab.cell = Some(Lattice {
        vectors: [[0., 6., 0.], [0., 2., 7.], [16., 3., -2.]],
    });
    slab.add_atom("C", [15., 4., 1.], None);
    slab.add_atom("O", [0.25, 1., 3.], None);
    slab.atoms[0].frozen = true;
    slab.crossings = Some(vec![ImageBond {
        a: 0,
        b: 1,
        image: [0, 0, 1],
        order: 2,
    }]);
    let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::PositionSlab(SlabPosition::Bottom));
    assert_eq!(tab.structure.atoms[0].xyz, [0., 4., 1.]);
    assert_eq!(tab.structure.atoms[1].xyz, [1.25, 4., 1.]);
    assert!(tab.structure.atoms[0].frozen);
    assert_eq!(tab.structure.bonds, [Bond3::normalized(0, 1, 2)]);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, slab);
    assert!(!tab.is_dirty());
}

#[test]
fn a_pinned_cluster_reports_its_image_contact_and_recovers_the_same_marker() {
    use reshiki::materials3d::SurfaceSiteKind;
    let mut slab = Structure::preset(super::Preset::Pt111Slab);
    slab.delete_atoms(&[12, 13]);
    let mut pair = Structure::empty();
    pair.add_atom("Pt", [0.; 3], None);
    pair.add_atom("Pt", [2.775, 0., 0.], None);
    let mut tab = super::Studio::new(None, slab.clone(), None, None, [1; 3]);
    tab.paste_cluster(pair.copy_surface_cluster(&[]).unwrap().into());
    handle_studio_local_action(&mut tab, Action::SetClusterHeight("3".into()));
    handle_studio_local_action(&mut tab, Action::SetClusterAzimuth("30".into()));
    let pending = tab.pending_cluster.as_ref().unwrap();
    let index = pending
        .sites
        .iter()
        .position(|s| s.kind == SurfaceSiteKind::Top && !s.occupied)
        .unwrap();
    tab.pick_cluster_site(index);
    let pinned = tab.pending_cluster.as_ref().unwrap();
    assert_eq!(pinned.selected_site, Some(index));
    let preview = pinned.positions.clone().unwrap();
    handle_studio_local_action(&mut tab, Action::SetClusterAzimuth("0".into()));
    let pending = tab.pending_cluster.as_ref().unwrap();
    assert!(pending.sites.is_empty() && pending.target.is_none());
    let error = pending.positions.as_ref().unwrap_err();
    assert!(
        error.contains("Pt–Pt") && error.contains("periodic copy") && error.contains("2.92 Å"),
        "{error}"
    );
    handle_studio_local_action(&mut tab, Action::ApplyCluster);
    assert_eq!(tab.structure, slab);
    assert!(!tab.can_undo());
    handle_studio_local_action(&mut tab, Action::SetClusterAzimuth("30".into()));
    let pinned = tab.pending_cluster.as_ref().unwrap();
    assert_eq!(pinned.selected_site, Some(index));
    assert_eq!(pinned.positions.as_ref().unwrap(), &preview);
    handle_studio_local_action(&mut tab, Action::ApplyCluster);
    assert_eq!(
        tab.structure.atoms[12..]
            .iter()
            .map(|a| a.xyz)
            .collect::<Vec<_>>(),
        preview
    );
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, slab);
}
