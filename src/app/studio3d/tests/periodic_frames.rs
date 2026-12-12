use super::super::{Action, structure::ImageBond};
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
fn imported_boundary_spring_matches_direct_forces_and_local_relaxation() {
    let s = boundary_pair(0.7, 9.3);
    assert!(s.bonds.is_empty());
    let mut direct = s.clone();
    direct.crossings.clear();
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
    assert!(periodic.frames.last().unwrap().energy_ev < start.energy_ev);
    assert!((start.energy_ev - reference.frames[0].energy_ev).abs() < 1e-10);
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
fn opposite_images_cancel_forces_but_both_contribute_to_strain_energy() {
    let mut s = boundary_pair(0., 1.4);
    s.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
    s.set_bond_order(0, 1, 1);
    let config = ComputeConfig {
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    let both = run_local_calculation(&s, &config);
    s.crossings.clear();
    let single = run_local_calculation(&s, &config);
    assert!(both.frames[0].fmax_ev_a.unwrap() < 1e-5);
    assert!(single.frames[0].fmax_ev_a.unwrap() > 0.1);
    assert!((both.frames[0].energy_ev - 2. * single.frames[0].energy_ev).abs() < 1e-6);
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
    assert!(applied.crossings.is_empty());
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
    s.crossings.push(ImageBond {
        a: 0,
        b: 1,
        image: [-1, 1, 0],
    });
    s.crossings.push(ImageBond {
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
    assert_eq!(s.crossings.len(), 2);
    assert_eq!(s.crossings[0].image, [0, 1, 0]);
    assert_eq!(s.crossings[1].image, [0, 1, 0]);
}

#[test]
fn drifting_pair_stays_together_when_only_one_atom_moves_over_half_a_cell() {
    let mut s = boundary_pair(0.7, 9.3);
    // The two sites move +5.1 and +4.9 Å respectively. Only the second wraps.
    s.apply_frame(&[[5.8, 0., 0.], [4.2, 0., 0.]], None);
    assert!(s.crossings.is_empty());
    assert_eq!(s.bonds.len(), 1);
    assert!((s.measure_distance(0, 1).unwrap() - 1.6).abs() < 1e-9);
}
