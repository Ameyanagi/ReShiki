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
            assert_eq!(tab.compute_result.as_ref().unwrap().frame_label(), state);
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
        tab.compute_result.as_ref().unwrap().frame_label(),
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
fn aligning_an_applied_frame_updates_save_and_send_and_undo_restores_the_frame() {
    let mut app = imported(WATER);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let before = studio(&app).structure.clone();
    app.tab.studio3d.as_mut().unwrap().mark_saved();
    let _ = app.studio3d_action(Action::AlignFrameToStart);
    let tab = studio(&app);
    assert!(tab.is_dirty());
    let aligned = tab.compute_result.as_ref().unwrap().frames[1]
        .coords
        .clone();
    assert_ne!(aligned[0], before.atoms[0].xyz);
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
        before.atoms[0].xyz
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
