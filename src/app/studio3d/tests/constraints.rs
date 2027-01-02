use super::super::compute::{self, BackendFamily};
#[cfg(not(target_arch = "wasm32"))]
use super::super::compute::{InternalConstraint, MlipModel};
use super::super::structure::CoordMoveMode;
use super::{ComputeConfig, ComputeTask, Lattice, Preset, Structure};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicBool;

#[test]
fn reversed_picks_toggle_the_same_freeze_and_restore_it_on_undo() {
    use super::super::{Action, Studio, handle_studio_local_action as act};
    for atoms in [&[0, 1][..], &[0, 1, 2], &[0, 1, 2, 8]] {
        let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        s.selection = atoms.to_vec();
        act(&mut s, Action::ToggleInternalFreeze);
        let frozen = s.structure.clone();
        s.selection.reverse();
        act(&mut s, Action::ToggleInternalFreeze);
        assert!(s.structure.constraints.is_empty(), "{atoms:?}");
        act(&mut s, Action::Undo);
        assert_eq!(s.structure, frozen);
        act(&mut s, Action::Redo);
        assert!(s.structure.constraints.is_empty());
    }
}

#[test]
fn unfreezing_a_legacy_duplicate_preserves_the_other_angle() {
    let mut structure = Structure::preset(Preset::Ethanol);
    assert!(structure.toggle_internal_freeze(&[0, 1, 2]));
    let mut reversed = structure.constraints[0].clone();
    reversed.atoms.reverse();
    structure.constraints.push(reversed);
    assert!(structure.toggle_internal_freeze(&[1, 0, 2]));
    assert!(!structure.toggle_internal_freeze(&[2, 1, 0]));
    assert_eq!(structure.constraints.len(), 1);
    assert!(structure.coordinate_frozen(&[2, 0, 1]));
}

#[test]
fn reversed_scan_replaces_its_freeze_in_both_input_formats() {
    use super::super::{Action, Studio, handle_studio_local_action as act};
    use super::{InputConfig, InputFormat, generate_files};
    for (atoms, gaussian, orca) in [
        (&[0, 1][..], "B 2 1 S 3 ", "B 1 0 = "),
        (&[0, 1, 2], "A 3 2 1 S 3 ", "A 2 1 0 = "),
        (&[0, 1, 2, 8], "D 9 3 2 1 S 3 ", "D 8 2 1 0 = "),
    ] {
        let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        s.selection = atoms.to_vec();
        act(&mut s, Action::ToggleInternalFreeze);
        let frozen = s.structure.clone();
        s.selection.reverse();
        s.scan_steps_input = "3".into();
        s.scan_step_size_input = "0.1".into();
        act(&mut s, Action::AddInternalScan);
        for (format, expected, conflict) in [
            (InputFormat::Gaussian, gaussian, " F\n"),
            (InputFormat::Orca, orca, "Constraints"),
        ] {
            let input = InputConfig {
                format,
                qc_job: reshiki::qc_input::Job::Optimize,
                ..Default::default()
            };
            let files = generate_files(&s.structure, &input, &s.compute).unwrap();
            let text = &files[0].text;
            assert_eq!(text.matches(expected).count(), 1, "{text}");
            assert!(!text.contains(conflict), "{text}");
        }
        assert_eq!(s.structure.constraints.len(), 1);
        assert_eq!(s.structure.constraints[0].atoms, s.selection);
        act(&mut s, Action::Undo);
        assert_eq!(s.structure, frozen);
        act(&mut s, Action::Redo);
        s.selection.reverse();
        act(&mut s, Action::ToggleInternalFreeze);
        assert_eq!(s.structure, frozen);
    }
}

#[test]
fn slab_cleave_clears_bulk_freezes_and_scans_only_on_success() {
    let mut structure = Structure::preset(Preset::CsPbI3Perovskite);
    assert!(structure.toggle_internal_freeze(&[1, 2]));
    assert!(structure.set_internal_scan(&[2, 1, 3], 3, 1.0));
    let bulk = structure.clone();
    assert!(structure.cleave_miller_slab(0, 0, 0, 2, 10.0).is_err());
    assert_eq!(structure, bulk);

    structure.cleave_miller_slab(0, 0, 1, 2, 10.0).unwrap();
    // The original Pb index now identifies the second Cs image.
    assert_eq!(structure.atoms[1].element, "Cs");
    assert!(structure.constraints.is_empty());
    assert!(
        structure
            .notes
            .last()
            .unwrap()
            .contains("freezes and scans")
    );
    assert_eq!(structure.frozen_count(), bulk.atoms.len());
}

#[test]
fn periodic_bond_edits_move_atoms_and_groups_along_the_measured_image() {
    use CoordMoveMode::{Atom, Fixed, Group};

    let mut base = Structure::preset(Preset::Ethanol);
    base.cell = Lattice::from_parameters(10.0, 10.0, 10.0, 90.0, 90.0, 90.0);
    base.atoms[0].xyz = [0.7, 0.0, 0.0];
    base.atoms[1].xyz = [9.3, 0.0, 0.0];
    assert!((base.measure_distance(0, 1).unwrap() - 1.4).abs() < 1e-9);

    for (left, right, x0, x1, oxygen_shift) in [
        (Fixed, Atom, 0.7, 9.1, 0.0),
        (Fixed, Group, 0.7, 9.1, -0.2),
        (Group, Group, 0.8, 9.2, -0.1),
    ] {
        let mut edited = base.clone();
        assert!(edited.set_bond_length_with_modes(0, 1, 1.6, left, right));
        assert!((edited.measure_distance(0, 1).unwrap() - 1.6).abs() < 1e-9);
        assert!((edited.atoms[0].xyz[0] - x0).abs() < 1e-9);
        assert!((edited.atoms[1].xyz[0] - x1).abs() < 1e-9);
        let shift = edited.atoms[2].xyz[0] - base.atoms[2].xyz[0];
        assert!((shift - oxygen_shift).abs() < 1e-9);
    }

    base.atoms[2].frozen = true;
    let mut edited = base.clone();
    assert!(!edited.set_bond_length_with_modes(0, 1, 1.6, Fixed, Group));
    assert!(!edited.set_bond_length_with_modes(0, 1, 6.0, Fixed, Atom));
    assert_eq!(edited, base);
    assert!(edited.set_bond_length_with_modes(0, 1, 1.6, Group, Group));
    assert!((edited.atoms[0].xyz[0] - 0.9).abs() < 1e-9);
    assert_eq!(edited.atoms[1..=2], base.atoms[1..=2]);
}

#[test]
fn surface_angle_moves_only_the_adsorbate_end() {
    use CoordMoveMode::{Atom, Fixed, Group};

    let slab = Structure::preset(Preset::Pt111Slab);
    let co = slab.measure_distance(12, 13).unwrap();
    for mode in [Atom, Group] {
        let mut edited = slab.clone();
        assert!(edited.set_bond_angle_deg_with_modes(8, 12, 13, 135., Fixed, mode));
        assert!((edited.measure_angle_deg(8, 12, 13).unwrap() - 135.).abs() < 1e-8);
        assert!((edited.measure_distance(12, 13).unwrap() - co).abs() < 1e-8);
        assert_eq!(edited.atoms[..13], slab.atoms[..13]);
    }
}

#[test]
fn periodic_angles_and_dihedrals_rotate_the_whole_wrapped_branch() {
    use super::super::structure::{add3, len3, sub3};
    use CoordMoveMode::{Fixed, Group};

    let cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    let mut molecule = Structure::empty();
    let a = molecule.add_atom("C", [-0.8, 5., 5.], None);
    let b = molecule.add_atom("C", [0.2, 5., 5.], Some(a));
    let c = molecule.add_atom("C", [0.2, 6., 5.], Some(b));
    let d = molecule.add_atom("C", [-0.8, 6., 6.], Some(c));
    molecule.add_atom("H", [0.2, 6., 6.], Some(d));
    let mut periodic = molecule.clone();
    periodic.cell = Some(cell);
    periodic.store_periodic_bonds();
    periodic.wrap_into_cell(cell).unwrap();
    let images = periodic.crossings.clone();
    assert_eq!(images.as_ref().unwrap().len(), 3);
    for torsion in [false, true] {
        for s in [&mut molecule, &mut periodic] {
            if torsion {
                assert!(s.set_dihedral_deg_with_modes([a, b, c, d], -65., Group, Group));
                assert!((s.measure_dihedral_deg(a, b, c, d).unwrap() + 65.).abs() < 1e-8);
            } else {
                assert!(s.set_bond_angle_deg_with_modes(a, b, c, 120., Fixed, Group));
                assert!((s.measure_angle_deg(a, b, c).unwrap() - 120.).abs() < 1e-8);
            }
        }
        assert_eq!(periodic.crossings, images);
        for (bond, image) in periodic.bonded_images() {
            let vector = |s: &Structure| sub3(s.atoms[bond.b].xyz, s.atoms[bond.a].xyz);
            let actual = add3(
                vector(&periodic),
                cell.cartesian(image.unwrap().map(f64::from)),
            );
            assert!(len3(sub3(actual, vector(&molecule))) < 1e-9, "{bond:?}");
        }
    }
}

fn constrained_ethanol() -> Structure {
    let mut structure = Structure::preset(Preset::Ethanol);
    structure.atoms[0].xyz[0] -= 0.15;
    structure.atoms[3].frozen = true;
    assert!(structure.toggle_internal_freeze(&[0, 1]));
    assert!(structure.toggle_internal_freeze(&[0, 1, 2]));
    assert!(structure.toggle_internal_freeze(&[0, 1, 2, 8]));
    structure
}

fn assert_constraints_held(original: &Structure, coords: &[[f64; 3]]) {
    assert_eq!(coords.len(), original.atoms.len());
    assert_eq!(coords[3], original.atoms[3].xyz);
    let mut frame = original.clone();
    for (atom, &xyz) in frame.atoms.iter_mut().zip(coords) {
        atom.xyz = xyz;
    }
    let measures = |s: &Structure| {
        [
            s.measure_distance(0, 1).unwrap(),
            s.measure_angle_deg(0, 1, 2).unwrap(),
            s.measure_dihedral_deg(0, 1, 2, 8).unwrap(),
        ]
    };
    for (target, value) in measures(original).into_iter().zip(measures(&frame)) {
        assert!((target - value).abs() < 1e-6, "{target} changed to {value}");
    }
}

#[test]
fn browser_force_fields_require_desktop_and_only_explicit_preview_runs() {
    use compute::ForceFieldKind;

    for force_field in [ForceFieldKind::Mmff94s, ForceFieldKind::Uff] {
        let mut molecule = Structure::preset(Preset::Ethanol);
        let mut config = ComputeConfig {
            family: BackendFamily::ForceField,
            force_field,
            ..ComputeConfig::default()
        };
        for task in [ComputeTask::SinglePoint, ComputeTask::GeometryOpt] {
            config.task = task;
            assert!(
                config
                    .browser_unavailability(&molecule, false)
                    .unwrap()
                    .contains("desktop")
            );
            assert_eq!(config.browser_unavailability(&molecule, true), None);
            #[cfg(not(target_arch = "wasm32"))]
            assert!(config.native_engine_ready(false));
        }
        assert!(molecule.toggle_internal_freeze(&[0, 1]));
        for force_local in [false, true] {
            assert!(
                config
                    .browser_unavailability(&molecule, force_local)
                    .unwrap()
                    .contains("frozen internal coordinates")
            );
        }
    }
}

#[test]
fn local_preview_holds_internal_coordinates_on_every_frame() {
    let structure = constrained_ethanol();
    // Local Preview must use the local potential even with another engine selected.
    let config = ComputeConfig {
        family: BackendFamily::ForceField,
        ..ComputeConfig::default()
    };
    let result = compute::run_local_calculation_cancellable(&structure, &config, None).unwrap();
    assert!(result.executed_backend.contains("Local Preview"));
    assert!(result.frames.len() > 1);
    assert!(result.final_frame().unwrap().delta_e_ev.unwrap() < 0.0);
    for frame in &result.frames {
        assert_constraints_held(&structure, &frame.coords);
    }
}

#[test]
fn cell_relaxation_rejects_internal_freezes() {
    let mut structure = Structure::preset(Preset::Pt111Slab);
    assert!(structure.toggle_internal_freeze(&[12, 13]));
    let config = ComputeConfig {
        task: ComputeTask::CellOpt,
        ..ComputeConfig::default()
    };
    let reason = config
        .unavailability_for_structure(&structure, true)
        .unwrap();
    assert_eq!(
        compute::run_local_calculation_cancellable(&structure, &config, None).unwrap_err(),
        reason
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn canceled_periodic_clean_does_not_try_another_model() {
    let cell = Structure::preset(Preset::Silicon);
    let mut config = ComputeConfig::default();
    config.set_mlip_model_for(MlipModel::PetOamL, true);
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    cancel.cancel();
    let flag = AtomicBool::new(false);
    let error = compute::run_clean_cascade(&cell, &config, 2, 3.5, &cancel, &flag).unwrap_err();
    assert_eq!(error, "Canceled");
}

#[cfg(all(not(target_arch = "wasm32"), any(feature = "xtb", feature = "mlip")))]
#[test]
#[ignore = "requires the official PET-OAM-L checkpoint"]
fn periodic_clean_runs_selected_pet_and_preserves_frozen_sites() {
    let mut cell = Structure::preset(Preset::Silicon);
    cell.atoms[0].frozen = true;
    cell.atoms[1].xyz[0] += 0.05;
    let mut config = ComputeConfig {
        task: ComputeTask::CellOpt,
        native_device: crate::appearance::MlipDevicePref::Cpu,
        ..Default::default()
    };
    config.set_mlip_model_for(MlipModel::PetOamL, true);
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let flag = AtomicBool::new(false);
    let result = compute::run_clean_cascade(&cell, &config, 2, 3.5, &cancel, &flag).unwrap();
    assert!(result.engine_label.starts_with("PET-OAM-L"), "{result:?}");
    assert!(result.fallback_note.is_none());
    assert_eq!(result.coords[0], cell.atoms[0].xyz);
    assert_eq!(result.held_frozen, 1);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn clean_and_relax_hold_each_frozen_coordinate_once() {
    let structure = constrained_ethanol();
    let config = ComputeConfig::default();
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let flag = AtomicBool::new(false);
    let clean = compute::run_clean_cascade(&structure, &config, 20, 3.5, &cancel, &flag).unwrap();
    let relax = compute::run_relax_after_edit(
        &structure,
        InternalConstraint::Bond { a: 1, b: 0 },
        &config,
        &cancel,
        &flag,
    )
    .unwrap();
    for outcome in [clean, relax] {
        assert_eq!(outcome.internal_constraint_count, 3);
        assert_eq!(outcome.held_frozen, 1);
        assert_constraints_held(&structure, &outcome.coords);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn worker_rejects_frozen_optimization_before_launch_but_allows_single_points() {
    let mut structure = constrained_ethanol();
    let mut config = ComputeConfig {
        mlip_model: MlipModel::CustomStdio,
        worker_cmd: format!("\"{}\" --help", std::env::current_exe().unwrap().display()),
        ..ComputeConfig::default()
    };
    let reason = config
        .unavailability_for_structure(&structure, false)
        .unwrap();
    assert!(reason.contains("frozen internal coordinates"));
    assert_eq!(
        compute::try_run_stdio_worker_cancellable(&structure, &config, &Default::default())
            .unwrap_err(),
        reason
    );
    assert!(
        config
            .unavailability_for_structure(&structure, true)
            .is_none()
    );
    config.task = ComputeTask::SinglePoint;
    assert!(
        config
            .unavailability_for_structure(&structure, false)
            .is_none()
    );
    config.task = ComputeTask::GeometryOpt;
    structure.constraints.clear();
    assert!(structure.set_internal_scan(&[0, 1], 2, 0.05));
    assert!(
        config
            .unavailability_for_structure(&structure, false)
            .is_none()
    );
}
