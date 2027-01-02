use super::super::{
    Action, Studio, StudioDocument, Tool, ViewportEvent, persistence::prepare_import, view,
};
use crate::app::{App, Message};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};

const WATER: &str = "3
Water initial
O 0 0 0
H 0.96 0 0
H -0.24 0.93 0
3
Water displaced
O 1 0 0
H 2.25 0 0
H 0.76 0.93 0
";

fn imported(xyz: &str) -> App {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::ImportedFile(
        app.tab.id,
        Ok(Some(
            prepare_import("trajectory.extxyz".into(), xyz).unwrap(),
        )),
    ));
    app
}

fn studio(app: &App) -> &Studio {
    app.tab.studio3d.as_deref().unwrap()
}

fn pick(index: usize) -> Action {
    Action::Viewport(ViewportEvent::ClickAtom {
        index,
        additive: false,
        alt: false,
    })
}

#[test]
fn queued_trajectory_frames_keep_the_electronic_state_at_the_time_of_queueing() {
    use super::super::{InputField, InspectorPage};
    let mut app = imported(WATER);
    for action in [
        Action::SelectPage(InspectorPage::Input),
        Action::InputField(InputField::Charge, "1".into()),
        Action::InputField(InputField::Multiplicity, "2".into()),
        Action::BatchAddTrajectory,
        Action::InputField(InputField::Charge, String::new()),
        Action::InputField(InputField::Multiplicity, String::new()),
    ] {
        let _ = app.studio3d_action(action);
    }
    assert_eq!(studio(&app).batch_queue.len(), 2);
    for (index, x) in [(0, 0.), (1, 1.)] {
        let _ = app.studio3d_action(Action::BatchLoadEntry(index));
        let s = studio(&app);
        assert!(s.status.contains("Loaded job"), "{}", s.status);
        assert_eq!(s.structure.atoms[0].xyz[0], x);
        assert_eq!(s.input.electronic_state(&s.structure), Ok((1, 2)));
    }
}

#[test]
fn annotation_status_copy_and_apply_follow_the_same_water_frame() {
    let mut app = imported(WATER);
    let _ = app.studio3d_action(Action::SetTool(Tool::Measure));
    for i in [0, 1] {
        let _ = app.studio3d_action(pick(i));
    }
    for (action, distance, working, state) in [
        (
            Action::ScrubTrajectory(0),
            0.96,
            0.96,
            "Frame 1 of 2 · Preview",
        ),
        (
            Action::ScrubTrajectory(1),
            1.25,
            0.96,
            "Frame 2 of 2 · Preview",
        ),
        (
            Action::ApplyTrajectoryFrame,
            1.25,
            1.25,
            "Frame 2 of 2 · Applied",
        ),
        (
            Action::ScrubTrajectory(0),
            0.96,
            1.25,
            "Frame 1 of 2 · Preview",
        ),
        (
            Action::ReturnToWorkingStructure,
            1.25,
            1.25,
            "Frame 2 of 2 · Applied",
        ),
        (Action::RevertTrajectory, 0.96, 0.96, "Working structure"),
    ] {
        let _ = app.studio3d_action(action);
        let tab = studio(&app);
        let vp = view::viewport(tab, CanvasTheme::Light, ColorTheme::default());
        assert_eq!(
            vp.measurement_structure.measure_distance(0, 1),
            Some(distance)
        );
        assert_eq!(tab.bond_length_input, format!("{distance:.3}"));
        assert!(
            tab.geometry_readout()
                .unwrap()
                .ends_with(&format!("{distance:.3} Å"))
        );
        let (count, xyz) = tab.selected_xyz().unwrap();
        assert_eq!(count, 2);
        let xs = xyz
            .lines()
            .skip(2)
            .map(|line| {
                line.split_whitespace()
                    .nth(1)
                    .unwrap()
                    .parse::<f64>()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(xs[1] - xs[0], distance);
        assert_eq!(
            StudioDocument::from_studio(tab)
                .structure
                .measure_distance(0, 1),
            Some(working)
        );
        if tab.show_working {
            assert_eq!(state, "Working structure");
            assert!(!tab.previewing());
        } else {
            assert_eq!(tab.compute_result.as_ref().unwrap().frame_status(), state);
        }
    }
}

#[test]
fn preview_angles_torsions_and_fractional_positions_follow_the_frame_cell() {
    let mut app = imported(
        "4
Lattice=\"8 0 0 0 8 0 0 0 8\"
C 0 1 0
C 0 0 0
C 1 0 0
C 1 1 0
4
Lattice=\"10 0 0 0 8 0 0 0 8\"
C 9 1 0
C 0 0 0
C 1 0 0
C 1 0 1
",
    );
    for action in [
        Action::ScrubTrajectory(1),
        Action::SetTool(Tool::Measure),
        pick(0),
    ] {
        let _ = app.studio3d_action(action);
    }
    let tab = studio(&app);
    assert!(
        tab.geometry_readout()
            .unwrap()
            .contains("frac (0.900, 0.125, 0.000)")
    );
    assert!(
        tab.selected_xyz()
            .unwrap()
            .1
            .contains("Lattice=\"10 0 0 0 8 0 0 0 8\"")
    );
    let _ = app.studio3d_action(pick(1));
    assert_eq!(studio(&app).bond_length_input, "1.414");
    let _ = app.studio3d_action(pick(2));
    assert_eq!(studio(&app).bond_angle_input, "135.0");
    let _ = app.studio3d_action(pick(3));
    let before = studio(&app).geometry_readout().unwrap();
    assert!(
        before.contains("θ=135.0°") && before.contains("90.0°"),
        "{before}"
    );
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    assert_eq!(studio(&app).geometry_readout().unwrap(), before);
    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    assert_eq!(
        studio(&app).geometry_readout().unwrap(),
        "θ=90.0° · φ=+0.0°"
    );
}

#[test]
fn preview_blocks_edits_but_keeps_navigation_measurement_and_undoable_results() {
    let mut app = imported(WATER);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    app.tab.studio3d.as_mut().unwrap().mark_saved();
    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::ContextMenu {
        pos: iced::Point::ORIGIN,
        atom: Some(0),
    }));
    let before = studio(&app).structure.clone();
    let history = studio(&app).undo_stack.len();
    for action in [
        Action::DuplicateSelected,
        Action::SetTool(Tool::Erase),
        Action::SetActiveElement("C".into()),
        Action::AddHydrogens,
        Action::NudgeSelected([1., 0., 0.]),
        Action::RotateSelection(true),
        Action::MoveSelection(false),
        Action::PasteCluster,
        Action::ApplyOverlayAlignment,
        Action::ApplyCellStrain,
        Action::ApplyZMatrix,
        Action::QuickCleanGeometry,
        Action::Viewport(ViewportEvent::DragAtom {
            index: 0,
            delta_world: [1., 0., 0.],
        }),
    ] {
        let _ = app.studio3d_action(action);
        assert!(studio(&app).status.contains("apply this frame"));
    }
    assert!(app.studio3d_gate(&Message::Delete).is_some());
    assert_eq!(studio(&app).structure, before);
    assert_eq!(studio(&app).undo_stack.len(), history);
    assert!(!studio(&app).is_dirty());
    assert!(studio(&app).context_menu.is_none());
    let old_camera = studio(&app).camera;
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::Orbit(10., 0., false)));
    assert_ne!(studio(&app).camera, old_camera);
    let _ = app.studio3d_action(Action::SetTool(Tool::Measure));
    let _ = app.studio3d_action(pick(1));
    assert_eq!(studio(&app).bond_length_input, "0.960");
    let _ = app.studio3d_action(Action::ReturnToWorkingStructure);
    let _ = app.studio3d_action(Action::DuplicateSelected);
    assert!(studio(&app).is_dirty());
    assert!(studio(&app).compute_result.is_none());
    let _ = app.studio3d_action(Action::Undo);
    let tab = studio(&app);
    assert!(!tab.is_dirty());
    assert_eq!(tab.structure, before);
    assert_eq!(
        tab.compute_result.as_ref().unwrap().frame_status(),
        "Frame 2 of 2 · Applied"
    );
    let _ = app.studio3d_action(Action::Redo);
    assert!(studio(&app).compute_result.is_none());
    let _ = app.studio3d_action(Action::Undo);
    let _ = app.studio3d_action(Action::RevertTrajectory);
    assert_eq!(studio(&app).structure.measure_distance(0, 1), Some(0.96));
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).structure, before);
    assert!(studio(&app).pre_apply_structure.is_some());
}

#[test]
fn reapplying_an_aligned_frame_updates_save_and_send_and_undo_restores_the_preview() {
    let mut app = imported(WATER);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let before = studio(&app).structure.clone();
    app.tab.studio3d.as_mut().unwrap().mark_saved();
    let _ = app.studio3d_action(Action::AlignFrameToStart);
    let tab = studio(&app);
    assert!(!tab.is_dirty());
    assert!(tab.previewing());
    assert_eq!(tab.compute_result.as_ref().unwrap().applied_frame, None);
    assert_eq!(StudioDocument::from_studio(tab).structure, before);
    let aligned = tab.compute_result.as_ref().unwrap().frames[1]
        .coords
        .clone();
    assert_ne!(aligned[0], before.atoms[0].xyz);
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let tab = studio(&app);
    assert!(tab.is_dirty());
    assert!(!tab.previewing());
    assert_eq!(
        StudioDocument::from_studio(tab).structure.atoms[0].xyz,
        aligned[0]
    );
    let _ = app.studio3d_action(Action::Undo);
    let tab = studio(&app);
    assert!(!tab.is_dirty());
    assert_eq!(tab.structure, before);
    assert_eq!(
        tab.compute_result.as_ref().unwrap().frames[1].coords[0],
        aligned[0]
    );
    let _ = app.studio3d_action(Action::Redo);
    let _ = app.studio3d_action(Action::SendTo2d);
    assert_eq!(
        app.tab.doc.models[0].frame_positions()[0],
        aligned[0].map(|x| x as f32)
    );
}

#[test]
fn paused_mode_measurement_and_copy_use_displaced_preview_positions() {
    let mut app = imported(WATER);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let tab = app.tab.studio3d.as_mut().unwrap();
    tab.compute_result
        .as_mut()
        .unwrap()
        .modes
        .push(super::super::compute::VibrationalMode {
            freq_cm1: 100.,
            ir_intensity_km_mol: None,
            displacements: vec![[0.; 3], [1., 0., 0.], [0.; 3]],
        });
    tab.mode_phase = std::f64::consts::FRAC_PI_2;
    for action in [
        Action::SetModeAmplitude(0.25),
        Action::SetTool(Tool::Measure),
        pick(0),
        pick(1),
    ] {
        let _ = app.studio3d_action(action);
    }
    let tab = studio(&app);
    let vp = view::viewport(tab, CanvasTheme::Light, ColorTheme::default());
    assert_eq!(vp.measurement_structure.measure_distance(0, 1), Some(1.5));
    assert!(tab.geometry_readout().unwrap().contains("1.500 Å"));
    assert!(tab.selected_xyz().unwrap().1.contains("2.500000"));
    let _ = app.studio3d_action(Action::ReturnToWorkingStructure);
    assert!(studio(&app).geometry_readout().unwrap().contains("1.250 Å"));
}

fn water_ensemble(xyz: &str) -> App {
    use super::super::{
        compute::ComputeTask,
        ensemble::{ConformerEnsemble, ConformerEntry},
    };
    let mut app = imported(xyz);
    let tab = app.tab.studio3d.as_mut().unwrap();
    let result = tab.compute_result.as_mut().unwrap();
    result.task = ComputeTask::Conformers;
    result.executed_backend = "Local Preview · Conformers".into();
    result.converged = false;
    tab.conformer_ensemble = Some(ConformerEnsemble {
        backend_label: "Local Preview".into(),
        temperature_k: 298.15,
        rotatable_bonds: 0,
        generated_starts: 2,
        entries: vec![
            ConformerEntry {
                rank: 1,
                frame_index: 0,
                rel_kcal: 0.,
                boltzmann_pct: 80.,
                rmsd_to_best_ang: 0.,
                converged: true,
            },
            ConformerEntry {
                rank: 2,
                frame_index: 1,
                rel_kcal: 0.82,
                boltzmann_pct: 20.,
                rmsd_to_best_ang: 0.2,
                converged: false,
            },
        ],
    });
    app
}

#[test]
fn multi_xyz_preserves_isotopes_and_positions_in_every_conformer() {
    use super::super::{Structure, ensemble::format_conformer_multixyz};
    let labelled = WATER.replace("\nO ", "\n18O ").replace("\nH ", "\nD ");
    let app = water_ensemble(&labelled);
    let tab = studio(&app);
    let result = tab.compute_result.as_ref().unwrap();
    let ensemble = tab.conformer_ensemble.as_ref().unwrap();
    let text = format_conformer_multixyz(&tab.structure, result, ensemble);
    let (molecule, reopened) = Structure::parse_multiframe_xyz("conformers.xyz", &text)
        .unwrap()
        .unwrap();
    assert_eq!(
        molecule
            .atoms
            .iter()
            .map(|atom| atom.isotope)
            .collect::<Vec<_>>(),
        [Some(18), Some(2), Some(2)]
    );
    assert_eq!(reopened.len(), result.frames.len());
    assert!(text.contains("preview strain weights at 298.15 K"));
    assert!(text.contains("all atoms vs #1"));
    assert!(text.lines().nth(1).unwrap().ends_with("converged"));
    assert!(text.lines().nth(6).unwrap().ends_with("step limit reached"));
    for (before, after) in result.frames.iter().zip(reopened) {
        assert_eq!(before.coords, after.coords);
    }
}

#[test]
fn returning_to_working_geometry_keeps_the_ensemble_available_through_edit_and_undo() {
    use super::super::{compute::ComputeTask, ensemble::format_conformer_multixyz};
    let mut app = water_ensemble(WATER);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ReturnToWorkingStructure);
    assert_eq!(
        studio(&app).displayed_structure().measure_distance(0, 1),
        Some(0.96)
    );
    let exported = |s: &Studio| {
        format_conformer_multixyz(
            &s.structure,
            s.compute_result.as_ref().unwrap(),
            s.conformer_ensemble.as_ref().unwrap(),
        )
    };
    let expected = exported(studio(&app));
    assert!(expected.contains("Pop = 20.0%"));
    let _ = app.studio3d_action(Action::SetTool(Tool::Move));
    for cancel in [true, false] {
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::BeginAtomDrag {
            index: 0,
            frame: None,
        }));
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::DragAtom {
            index: 0,
            delta_world: [0.1, 0., 0.],
        }));
        assert!(studio(&app).conformer_ensemble.is_none());
        if cancel {
            let _ = app.studio3d_gate(&Message::Escape);
        } else {
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::EndAtomDrag));
            let _ = app.studio3d_action(Action::Undo);
        }
        assert_eq!(exported(studio(&app)), expected);
    }
    let _ = app.studio3d_action(pick(0));
    let _ = app.studio3d_action(Action::DuplicateSelected);
    assert!(studio(&app).conformer_ensemble.is_none());
    let _ = app.studio3d_action(Action::Undo);
    let restored = studio(&app);
    assert!(restored.show_working && !restored.previewing());
    assert_eq!(
        restored
            .conformer_ensemble
            .as_ref()
            .unwrap()
            .generated_starts,
        2
    );
    assert_eq!(
        restored.compute_result.as_ref().unwrap().task,
        ComputeTask::Conformers
    );
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    assert_eq!(
        studio(&app).displayed_structure().measure_distance(0, 1),
        Some(1.25)
    );
}

#[test]
fn coordinate_import_during_a_move_keeps_new_atoms_after_escape() {
    let mut app = imported("2\nHydrogen\nH 0 0 0\nH 0.74 0 0\n");
    let tab = app.tab.id;
    let _ = app.studio3d_action(Action::SetTool(Tool::Move));
    app.tab.studio3d.as_mut().unwrap().begin_import();
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::BeginAtomDrag {
        index: 0,
        frame: None,
    }));
    let _ = app.studio3d_action(Action::Viewport(ViewportEvent::DragAtom {
        index: 0,
        delta_world: [0.1, 0., 0.],
    }));
    assert!(app.studio_move_active());
    let moved = studio(&app).structure.clone();
    let file = prepare_import("water.extxyz".into(), WATER).map(Some);
    let _ = app.update(Message::Tab(
        tab,
        Box::new(Message::Studio3d(Action::ImportedFile(tab, file))),
    ));
    assert_eq!(app.tab.id, tab);
    let water = studio(&app).structure.clone();
    assert_eq!(water.atoms.len(), 3);
    assert!(!app.studio_move_active());
    let _ = app.update(Message::Escape);
    assert_eq!(studio(&app).structure.atoms.len(), 3);
    assert!(studio(&app).has_trajectory());
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).structure, moved);
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).structure.atoms[0].xyz, [0., 0., 0.]);
    let _ = app.studio3d_action(Action::Redo);
    assert_eq!(studio(&app).structure, moved);
    let _ = app.studio3d_action(Action::Redo);
    assert_eq!(studio(&app).structure, water);
    assert!(studio(&app).has_trajectory());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn animation_export_tracks_amplitude_and_samples_both_ends_of_long_paths() {
    use super::super::{analyze::AnimationExportSpec, compute::VibrationalMode};
    let mut app = imported(WATER);
    let tab = app.tab.studio3d.as_mut().unwrap();
    let spec = |tab: &Studio| {
        AnimationExportSpec::from_studio(tab, CanvasTheme::Light, ColorTheme::default()).unwrap()
    };
    let result = tab.compute_result.as_mut().unwrap();
    result.active_frame = 0;
    result.modes.push(VibrationalMode {
        freq_cm1: 100.,
        ir_intensity_km_mol: None,
        displacements: vec![[0.; 3], [1., 0., 0.], [0.; 3]],
    });
    for amplitude in [1.5, 0.] {
        tab.mode_amplitude = amplitude;
        let animation = spec(tab);
        assert_eq!(animation.frame_count(), 16);
        assert!((animation.frame_coords[4][1][0] - 0.96 - f64::from(amplitude)).abs() < 1e-9);
    }
    let result = tab.compute_result.as_mut().unwrap();
    result.modes.clear();
    let mut frame = result.frames[0].clone();
    result.frames = (0..119)
        .map(|i| {
            frame.coords[0][0] = i as f64;
            frame.clone()
        })
        .collect();
    let animation = spec(tab);
    assert_eq!(animation.frame_coords.len(), 60);
    assert_eq!(animation.frame_coords[0][0][0], 0.);
    assert_eq!(animation.frame_coords[59][0][0], 118.);
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "PET-OAM-L checkpoint, RESHIKI_PET_QA_CELL (periodic XYZ) and RESHIKI_UI_QA_DIR"]
async fn periodic_pet_render_md_in_studio() {
    use super::super::{
        InspectorPage,
        compute::{ComputeTask, MlipModel, run_native_xtb_or_mlip},
    };
    use crate::app::workspace::layout_snapshots::snapshot;
    use crate::appearance::MlipDevicePref;
    use iced::advanced::renderer::Headless;
    let path = std::env::var_os("RESHIKI_PET_QA_CELL").unwrap();
    let dir = std::path::PathBuf::from(std::env::var_os("RESHIKI_UI_QA_DIR").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = imported(&std::fs::read_to_string(path).unwrap());
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let size = iced::Size::new(1280., 860.);
    for action in [
        Action::SelectPage(InspectorPage::Compute),
        Action::SetMlipModel(MlipModel::PetOamL),
        Action::SetComputeTask(ComputeTask::MolecularDynamics),
        Action::SetNativeDevice(MlipDevicePref::Auto),
        Action::ToggleMlipModels,
    ] {
        let _ = app.studio3d_action(action);
    }
    snapshot(&mut app, &mut renderer, size, &dir.join("pet-models.png"));
    let _ = app.studio3d_action(Action::ToggleMlipModels);
    let studio = app.tab.studio3d.as_mut().unwrap();
    assert_eq!(studio.compute.mlip_model, MlipModel::PetOamL);
    studio.compute.set_step_count("30".into());
    studio.compute.md_timestep_input = "0.5".into();
    let result = run_native_xtb_or_mlip(
        &studio.structure,
        &studio.compute,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    assert_eq!(result.frames.len(), 31);
    let backend = studio.compute.pet_config().unwrap().backend();
    assert!(backend.starts_with("Rust · "));
    assert!(result.executed_backend.contains(backend));
    studio.finish_compute(studio.geometry_state_id, false, Ok(result));
    snapshot(&mut app, &mut renderer, size, &dir.join("pet-md.png"));
}
