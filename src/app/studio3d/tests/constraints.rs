use super::super::compute::{self, BackendFamily};
#[cfg(not(target_arch = "wasm32"))]
use super::super::compute::{InternalConstraint, MlipModel};
use super::{ComputeConfig, ComputeTask, Preset, Structure};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicBool;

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
    assert!(result.final_frame().unwrap().delta_e_ev < 0.0);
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
fn clean_and_relax_hold_each_frozen_coordinate_once() {
    let structure = constrained_ethanol();
    let config = ComputeConfig::default();
    let cancel = reshiki_xtb_worker::client::Cancel::default();
    let flag = AtomicBool::new(false);
    let clean =
        compute::run_clean_cascade_cancellable(&structure, &config, 20, 3.5, &cancel, &flag)
            .unwrap();
    let relax = compute::run_relax_after_edit_cancellable(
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
        worker_cmd: format!("\"{}/Cargo.toml\"", env!("CARGO_MANIFEST_DIR")),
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
