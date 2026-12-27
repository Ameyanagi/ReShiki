use super::super::{Preset, Tool, ViewportEvent, handle_studio_local_action};
use super::*;
use reshiki::qcdata::{BasisSet, Beta, OrbitalSet, Shell};

fn atom_studio() -> Studio {
    let mut structure = Structure::empty();
    structure.add_atom("B", [0.; 3], None);
    Studio::new(None, structure, None, None, [1; 3])
}

fn spectrum() -> Arc<Spectrum> {
    // Three orthogonal p functions. Shared alpha/beta rows, distinct occupations.
    let orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: vec![Shell {
                atom: 0,
                l: 1,
                pure: false,
                exponents_per_bohr2: vec![0.6],
                coefficients: vec![1.],
            }],
        }),
        core_electrons: vec![2],
        alpha: OrbitalSet {
            energies_hartree: vec![-0.5, -0.2, 0.1],
            occupations: vec![1., 1., 0.],
            symmetries: vec![],
            rows: vec![0, 1, 2],
            coefficients: vec![1., 0., 0., 0., 1., 0., 0., 0., 1.],
        },
        beta: Beta::SameOrbitals {
            occupations: vec![1., 0., 0.],
        },
    };
    Arc::new(Spectrum {
        positions: vec![[0.; 3]],
        columns: columns(&orbitals),
        orbitals,
        warning: None,
    })
}

#[test]
fn studio_orbital_uses_spin_occupations_and_keeps_the_working_model_clean() {
    let mut studio = atom_studio();
    let original = studio.structure.clone();
    let source = studio.orbital_source();
    let (id, cancel) = studio.orbitals.begin(source, None);
    let spectrum = spectrum();
    studio.finish_orbital(id, spectrum.clone().preview(None, ISO, &cancel));
    assert_eq!(studio.selected_orbital(), Some((0, 1)));
    assert_eq!(studio.orbital_columns()[0].homo(), Some(1));
    assert_eq!(studio.orbital_columns()[1].lumo(), Some(1));
    assert!(studio.visible_orbital().is_some());
    handle_studio_local_action(&mut studio, Action::ToggleOrbital);
    assert!(studio.visible_orbital().is_none());
    handle_studio_local_action(&mut studio, Action::ToggleOrbital);
    assert_eq!(studio.visible_orbital().unwrap().id, id);
    let pick = Some((1, 1));
    let (next, cancel) = studio.orbitals.begin(source, pick);
    assert!(studio.visible_orbital().is_none());
    studio.finish_orbital(next, spectrum.clone().preview(pick, ISO, &cancel));
    let surface = studio.visible_orbital().unwrap();
    assert_eq!(surface.id, next);
    assert_eq!(surface.figure.orbital.spin, Spin::Beta);
    assert_eq!(surface.figure.orbital.index, 1);
    assert!(!surface.meshes.0[0].triangles.is_empty());
    assert!(spectrum.preview(Some((1, 3)), ISO, &cancel).is_err());
    assert_eq!(studio.structure, original);
    assert!(!studio.is_dirty() && !studio.can_undo());
    assert!(studio.compute_result.is_none());
    studio.selection = vec![0];
    handle_studio_local_action(&mut studio, Action::NudgeSelected([1., 0., 0.]));
    assert!(studio.visible_orbital().is_none() && studio.orbital_columns().is_empty());
}

#[cfg(feature = "xtb")]
#[tokio::test]
async fn studio_orbital_isovalue_recovers_a_weak_lumo_without_rerunning_xtb() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    let mut studio = atom_studio();
    studio.page = InspectorPage::Compute;
    let source = studio.orbital_source();
    let pick = Some((0, 2));
    let (id, cancel) = studio.orbitals.begin(source, pick);
    let mut data = spectrum();
    // A weak p_z lobe with peak amplitude between 0.02 and 0.05.
    Arc::get_mut(&mut data).unwrap().orbitals.alpha.coefficients[8] = 0.08;
    studio.finish_orbital(id, data.clone().preview(pick, ISO, &cancel));
    assert!(studio.visible_orbital().is_none());
    assert!(studio.orbital_error().unwrap().contains("lower isovalue"));
    app.tab.studio3d = Some(Box::new(studio));

    let _ = app.studio3d_action(Action::SetOrbitalIsovalue(0));
    let _ = app.studio3d_action(Action::CancelOrbitals);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(
        studio
            .orbital_error()
            .unwrap()
            .contains("Surface build canceled")
    );
    assert_eq!(studio.selected_orbital(), pick);

    let task = app.studio3d_action(Action::SetOrbitalIsovalue(0));
    let mut stream = iced_runtime::task::into_stream(task).expect("surface rebuild");
    while let Some(event) = stream.next().await {
        if let iced_runtime::Action::Output(message) = event {
            let _ = app.update(message);
        }
    }
    let studio = app.tab.studio3d.as_ref().unwrap();
    let surface = studio.visible_orbital().unwrap();
    assert_eq!(surface.figure.iso, PRESETS[0]);
    assert_eq!(studio.selected_orbital(), pick);
    assert!(Arc::ptr_eq(
        &data,
        studio.orbitals.spectrum.as_ref().unwrap()
    ));
    assert!(studio.orbital_error().is_none());
    assert!(!studio.is_dirty() && !studio.can_undo());

    let id = surface.id;
    let _ = app.studio3d_action(Action::SetOrbitalIsovalue(0));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.visible_orbital().unwrap().id, id);
    assert!(!studio.orbital_running());

    let _ = app.studio3d_action(Action::SetOrbitalIsovalue(2));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.orbital_running() && studio.visible_orbital().is_none());
    assert_eq!(studio.orbital_isovalue(), PRESETS[2]);
}

fn preview_atom() -> Studio {
    let mut studio = atom_studio();
    studio.structure.atoms[0].xyz = [2., 0., 0.];
    let config = ComputeConfig {
        task: ComputeTask::SinglePoint,
        ..Default::default()
    };
    let mut result = compute::run_local_calculation(&studio.structure, &config);
    result.frames[0].coords[0] = [0.; 3];
    studio.finish_compute(studio.geometry_state_id, false, Ok(result));
    handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
    studio
}

#[test]
fn studio_orbital_returns_to_equilibrium_after_changing_vibration_amplitude() {
    let mut studio = preview_atom();
    let result = studio.compute_result.as_mut().unwrap();
    result.task = ComputeTask::Frequencies;
    result.modes.push(compute::VibrationalMode {
        freq_cm1: 120.,
        ir_intensity_km_mol: None,
        displacements: vec![[0.2, 0., 0.]],
    });
    let source = studio.orbital_source();
    let (id, cancel) = studio.orbitals.begin(source, None);
    let spectrum = spectrum();
    studio.finish_orbital(id, spectrum.clone().preview(None, ISO, &cancel));
    let mesh = studio.visible_orbital().unwrap().meshes.0.clone();

    handle_studio_local_action(&mut studio, Action::SetModeAmplitude(0.9));
    assert_eq!(studio.selected_orbital(), Some((0, 1)));
    handle_studio_local_action(&mut studio, Action::ToggleModeAnimation);
    assert!(studio.visible_orbital().is_none());
    studio.mode_phase = std::f64::consts::FRAC_PI_2;
    handle_studio_local_action(&mut studio, Action::ToggleModeAnimation);
    handle_studio_local_action(&mut studio, Action::SetModeAmplitude(0.4));
    assert!(studio.visible_orbital().is_none());
    assert!(studio.orbital_structure().is_err());

    handle_studio_local_action(&mut studio, Action::SelectMode(0));
    assert!(Arc::ptr_eq(
        studio.orbitals.spectrum.as_ref().unwrap(),
        &spectrum
    ));
    assert!(Arc::ptr_eq(
        &studio.visible_orbital().unwrap().meshes.0,
        &mesh
    ));
    assert!(!studio.is_dirty() && !studio.can_undo());
}

#[test]
fn studio_orbital_survives_move_press_and_escape_on_working_and_preview_frames() {
    for preview in [false, true] {
        let (mut app, _) = App::new();
        let mut studio = if preview {
            preview_atom()
        } else {
            atom_studio()
        };
        let original = studio.structure.clone();
        let source = studio.orbital_source();
        let (id, cancel) = studio.orbitals.begin(source, None);
        let data = spectrum();
        studio.finish_orbital(id, data.clone().preview(None, ISO, &cancel));
        let meshes = studio.visible_orbital().unwrap().meshes.0.clone();
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
        studio.tool = Tool::Move;
        app.tab.studio3d = Some(Box::new(studio));

        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::BeginAtomDrag {
            index: 0,
            frame: None,
        }));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.visible_orbital().is_some(), !preview);
        assert_eq!(
            studio.orbital_unavailable(),
            Some("Finish moving atoms first.")
        );
        for _ in 0..2 {
            let _ = app.studio3d_action(Action::Viewport(ViewportEvent::DragAtom {
                index: 0,
                delta_world: [0.25, 0., 0.],
            }));
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(studio.visible_orbital().is_none());
            assert!(studio.orbitals.spectrum.is_none());
        }
        let _ = app.studio3d_gate(&Message::Escape);
        let studio = app.tab.studio3d.as_mut().unwrap();
        assert_eq!(studio.structure, original);
        assert!(!studio.can_undo() && !studio.is_dirty());
        assert_eq!(studio.visible_orbital().is_some(), !preview);
        handle_studio_local_action(studio, Action::SelectPage(InspectorPage::Compute));
        assert_eq!(studio.selected_orbital(), Some((0, 1)));
        assert!(Arc::ptr_eq(
            &data,
            studio.orbitals.spectrum.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &meshes,
            &studio.visible_orbital().unwrap().meshes.0
        ));
    }
}

#[test]
fn studio_orbital_move_never_revives_workers_or_reuses_ids_on_commit() {
    let mut studio = atom_studio();
    let source = studio.orbital_source();
    let (id, cancel) = studio.orbitals.begin(source, None);
    studio.finish_orbital(id, spectrum().preview(None, ISO, &cancel));
    let (pending, cancel) = studio.orbitals.begin(source, Some((1, 1)));
    for commit in [false, true] {
        studio.handle_viewport_event(ViewportEvent::BeginAtomDrag {
            index: 0,
            frame: None,
        });
        studio.handle_viewport_event(ViewportEvent::DragAtom {
            index: 0,
            delta_world: [0.5, 0., 0.],
        });
        assert!(cancel.is_cancelled());
        if commit {
            studio.handle_viewport_event(ViewportEvent::EndAtomDrag);
        } else {
            let start = studio.dragging_snapshot.take().unwrap();
            studio.cancel_move(start);
            studio.finish_orbital(pending, Err("late selection".into()));
            assert!(!studio.orbital_running());
            assert!(studio.orbital_error().unwrap().contains("canceled"));
            assert!(!studio.orbital_columns().is_empty());
        }
    }
    assert!(studio.orbitals.spectrum.is_none() && studio.suspended_orbitals.is_none());
    assert!(studio.can_undo());
    let source = studio.orbital_source();
    let (next, _) = studio.orbitals.begin(source, None);
    assert!(next > pending);
    studio.finish_orbital(pending, Err("late selection".into()));
    assert!(studio.orbital_running());
}

#[test]
fn studio_orbital_first_result_retires_working_jobs_and_surfaces() {
    for completed in [false, true] {
        let mut studio = atom_studio();
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
        let source = studio.orbital_source();
        let (id, cancel) = studio.orbitals.begin(source, None);
        if completed {
            studio.finish_orbital(id, spectrum().preview(None, ISO, &cancel));
        }
        handle_studio_local_action(&mut studio, Action::SetBackendFamily(BackendFamily::Xtb));
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
        assert_eq!(studio.visible_orbital().is_some(), completed);
        assert_eq!(studio.orbital_running(), !completed);
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
        assert_eq!(studio.visible_orbital().is_some(), completed);
        assert_eq!(studio.orbital_running(), !completed);

        let config = ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        };
        let mut result = compute::run_local_calculation(&studio.structure, &config);
        result.frames[0].coords[0][0] = 2.;
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        if !completed {
            assert!(cancel.is_cancelled());
            studio.finish_orbital(id, Err("late working geometry".into()));
        }
        assert!(studio.orbitals.source.is_none());
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
        assert!(studio.visible_orbital().is_none());
        assert!(studio.selected_orbital().is_none() && studio.orbital_columns().is_empty());
        assert!(studio.orbital_error().is_none());
    }
}

#[test]
fn studio_orbital_finishes_off_page_and_appears_only_with_its_frame() {
    let mut studio = preview_atom();
    let source = studio.orbital_source();
    let (id, cancel) = studio.orbitals.begin(source, None);
    handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
    studio.finish_orbital(id, spectrum().preview(None, ISO, &cancel));
    assert!(studio.visible_orbital().is_none());
    assert_eq!(studio.structure.atoms[0].xyz, [2., 0., 0.]);

    handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
    assert_eq!(studio.visible_orbital().unwrap().id, id);
    assert_eq!(studio.selected_orbital(), Some((0, 1)));
    assert!(!studio.can_undo() && !studio.is_dirty());
}

#[test]
fn studio_orbital_cancels_hidden_work_when_its_geometry_or_path_is_replaced() {
    for remove_path in [false, true] {
        let mut studio = preview_atom();
        if remove_path {
            studio.compute_result.as_mut().unwrap().task = ComputeTask::Neb;
        }
        let source = studio.orbital_source();
        let (id, cancel) = studio.orbitals.begin(source, None);
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
        assert!(!cancel.is_cancelled());
        if remove_path {
            studio.invalidate_neb_path();
        } else {
            studio.selection = vec![0];
            handle_studio_local_action(&mut studio, Action::SetAtomCharge(1));
        }
        assert!(cancel.is_cancelled());
        studio.finish_orbital(id, Err("late result".into()));
        assert!(studio.orbitals.source.is_none() && studio.orbitals.error.is_none());
    }
}

fn preview_neb() -> Studio {
    let mut studio = preview_atom();
    let result = studio.compute_result.as_mut().unwrap();
    result.task = ComputeTask::Neb;
    let ts = result.frames[0].clone();
    result.frames = (-4..=4)
        .map(|offset| {
            let mut image = ts.clone();
            image.coords[0][0] = f64::from(offset);
            image
        })
        .collect();
    studio.neb_summary = Some(super::super::ensemble::NebPathSummary {
        backend_label: "Test path".into(),
        ts_image: 4,
        mode_saddle: None,
        saved_ts_guess: false,
        reaction_energy_kcal: 0.,
        energies_kcal: vec![],
        arc_lengths_a: vec![],
        is_idpp_only: true,
    });
    studio
}

#[test]
fn studio_orbital_reuses_the_ts_lumo_only_on_the_original_image_and_path() {
    let mut studio = preview_neb();
    handle_studio_local_action(&mut studio, Action::JumpToNebTs);
    let source = studio.orbital_source();
    let data = spectrum();
    let pick = Some((0, 2));
    let (id, cancel) = studio.orbitals.begin(source, pick);
    studio.finish_orbital(id, data.clone().preview(pick, ISO, &cancel));
    let meshes = studio.visible_orbital().unwrap().meshes.0.clone();
    for away in [Action::ScrubTrajectory(5), Action::RevertTrajectory] {
        handle_studio_local_action(&mut studio, away);
        assert!(studio.visible_orbital().is_none());
        assert!(studio.selected_orbital().is_none() && studio.orbital_columns().is_empty());
        handle_studio_local_action(&mut studio, Action::JumpToNebTs);
        assert_eq!(studio.selected_orbital(), pick);
        assert!(Arc::ptr_eq(
            &data,
            studio.orbitals.spectrum.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            &meshes,
            &studio.visible_orbital().unwrap().meshes.0
        ));
    }
    assert!(!studio.can_undo() && !studio.is_dirty());

    // The replacement opens at the same index with identical coordinates.
    let replacement = studio.compute_result.clone().unwrap();
    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(5));
    studio.finish_compute(studio.geometry_state_id, false, Ok(replacement));
    assert!(studio.visible_orbital().is_none() && studio.orbitals.spectrum.is_none());
}

#[test]
fn studio_orbital_cancels_only_when_a_ts_jump_changes_the_image() {
    let mut studio = preview_neb();
    let source = studio.orbital_source();
    let (first, cancel) = studio.orbitals.begin(source, None);
    handle_studio_local_action(&mut studio, Action::ToggleForceVectors);
    assert!(!cancel.is_cancelled());
    handle_studio_local_action(&mut studio, Action::JumpToNebTs);
    assert!(cancel.is_cancelled());
    studio.finish_orbital(first, Err("late frame".into()));
    assert!(studio.orbitals.source.is_none() && studio.orbitals.error.is_none());

    let source = studio.orbital_source();
    let (_, current) = studio.orbitals.begin(source, None);
    handle_studio_local_action(&mut studio, Action::JumpToNebTs);
    assert!(!current.is_cancelled() && studio.orbital_running());
}

#[test]
fn studio_orbital_tracks_displayed_frame_without_applying_or_replacing_results() {
    let mut studio = Studio::new(None, Structure::preset(Preset::Benzene), None, None, [1; 3]);
    let original = studio.structure.clone();
    let config = ComputeConfig {
        task: ComputeTask::GeometryOpt,
        steps_input: "8".into(),
        ..Default::default()
    };
    let mut result = compute::run_local_calculation(&studio.structure, &config);
    let count = result.frames.len();
    result.active_frame = 1;
    let coords = result.frames[1].coords.clone();
    studio.compute_result = Some(result);
    studio.compute_source_state_id = Some(studio.geometry_state_id);
    assert_eq!(studio.orbital_structure().unwrap(), original);
    studio.page = InspectorPage::Compute;
    let displayed = studio.orbital_structure().unwrap();
    assert!(displayed.atoms.iter().map(|a| a.xyz).eq(coords));
    let source = studio.orbital_source();
    let (id, cancel) = studio.orbitals.begin(source, None);
    handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
    assert!(cancel.is_cancelled());
    studio.finish_orbital(id, Err("late frame".into()));
    assert!(studio.orbital_error().is_none());
    assert_eq!(studio.structure, original);
    let result = studio.compute_result.as_ref().unwrap();
    assert_eq!(result.frames.len(), count);
    assert_eq!(result.active_frame, 0);
    assert!(result.applied_frame.is_none());
    studio.compute_result.as_mut().unwrap().frames[0]
        .coords
        .pop();
    assert!(studio.orbital_structure().is_err());
}

#[test]
fn canceled_replaced_and_closed_orbital_jobs_cannot_touch_the_calculation() {
    let mut studio = atom_studio();
    let calculation = studio.compute_job.start();
    let source = studio.orbital_source();
    let (old, first) = studio.orbitals.begin(source, None);
    let (id, current) = studio.orbitals.begin(source, None);
    assert!(first.is_cancelled());
    studio.finish_orbital(old, Err("late".into()));
    assert!(studio.orbital_running());
    assert!(studio.orbital_error().is_none());
    handle_studio_local_action(&mut studio, Action::CancelOrbitals);
    assert!(current.is_cancelled());
    studio.finish_orbital(id, Err("late".into()));
    assert!(!studio.orbital_running());
    assert!(studio.orbital_error().unwrap().contains("canceled"));
    assert!(studio.compute_job.running() && !calculation.xtb.is_cancelled());
    let (_, closing) = studio.orbitals.begin(source, None);
    drop(studio);
    assert!(closing.is_cancelled());
}

#[test]
fn studio_orbital_uses_the_gfn2_element_limit_even_with_gfn_ff_selected() {
    let mut structure = Structure::empty();
    structure.add_atom("U", [0.; 3], None);
    let mut studio = Studio::new(None, structure, None, None, [1; 3]);
    studio.page = InspectorPage::Compute;
    studio.compute.xtb_method = XtbMethod::GfnFf;
    let input = studio.engine_input();
    assert_eq!(XtbMethod::GfnFf.input_unavailability(input), None);
    let reason = XtbMethod::Gfn2Xtb.input_unavailability(input).unwrap();
    assert_eq!(studio.orbital_unavailable(), Some(reason));

    let (mut app, _) = App::new();
    app.tab.studio3d = Some(Box::new(studio));
    let _ = app.studio3d_action(Action::RunOrbitals);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.status, reason);
    assert!(!studio.orbital_running());
    assert_eq!(studio.compute.xtb_method, XtbMethod::GfnFf);
}

#[test]
fn studio_orbital_declines_periodic_or_hidden_geometry() {
    let mut studio = atom_studio();
    studio.render_style = RenderStyle::Wireframe;
    assert!(studio.orbital_unavailable().unwrap().contains("Wireframe"));
    studio.render_style = RenderStyle::BallAndStick;
    studio.structure = Structure::preset(Preset::NaCl);
    assert!(studio.orbital_structure().is_err());
    studio.structure = Structure::empty();
    assert!(studio.orbital_structure().is_err());
}

#[cfg(feature = "xtb")]
#[test]
#[ignore = "set RESHIKI_XTB_EXECUTABLE to an engine-enabled worker"]
fn native_gfn2_studio_frontier_fields() {
    let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    let cfg = ComputeConfig {
        family: BackendFamily::Xtb,
        xtb_method: XtbMethod::Gfn2Xtb,
        task: ComputeTask::SinglePoint,
        threads: 1,
        ..Default::default()
    };
    let structure = Structure::preset(Preset::Benzene);
    let cancel = Cancel::default();
    let data = Arc::new(Spectrum::compute(&exe, &structure, &cfg, &cancel).unwrap());
    let col = &data.columns[0];
    assert!(data.warning.is_none());
    for level in [col.homo().unwrap(), col.lumo().unwrap()] {
        let preview = data
            .clone()
            .preview(Some((0, level)), ISO, &cancel)
            .unwrap();
        let meshes = preview.meshes.as_ref().unwrap();
        assert!(meshes.0.iter().all(|mesh| !mesh.triangles.is_empty()));
    }
}

#[cfg(feature = "xtb")]
#[test]
#[ignore = "set RESHIKI_XTB_EXECUTABLE to an engine-enabled worker"]
fn native_gfn2_studio_no_radical_frontiers() {
    use reshiki::models3d::surface::orbital::OrbitalField;

    let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    let cfg = ComputeConfig {
        family: BackendFamily::Xtb,
        xtb_method: XtbMethod::Gfn2Xtb,
        task: ComputeTask::SinglePoint,
        threads: 1,
        ..Default::default()
    };
    let xyz = [[8., -6., 3.], [8., -6., 4.15]];
    let mut molecule = Structure::empty();
    molecule.add_atom("N", xyz[0], None);
    molecule.add_atom("O", xyz[1], None);
    let mut studio = Studio::new(None, molecule, None, None, [1; 3]);
    studio.page = InspectorPage::Compute;
    let source = studio.orbital_source();
    let cancel = Cancel::default();
    let data = Arc::new(Spectrum::compute(&exe, &studio.structure, &cfg, &cancel).unwrap());
    assert_eq!(data.positions, xyz);

    // Neutral NO has 11 valence electrons. Smearing may split an occupation
    // across the degenerate π* pair. Each frontier follows its spin total.
    assert!(matches!(data.orbitals.beta, Beta::SameOrbitals { .. }));
    let [alpha, beta] = data.columns.as_slice() else {
        panic!("expected the two spin columns of a doublet");
    };
    let a = alpha.occupations.iter().sum::<f64>();
    let b = beta.occupations.iter().sum::<f64>();
    assert!(
        (a + b - 11.).abs() < 1e-6 && (a - b - 1.).abs() < 1e-6,
        "α={a} β={b}"
    );
    assert_eq!((alpha.homo(), alpha.lumo()), (Some(5), Some(6)));
    assert_eq!((beta.homo(), beta.lumo()), (Some(4), Some(5)));
    assert_eq!(alpha.energies_ev, beta.energies_ev);

    // GFN2 shares spatial orbitals. Sample the same signed field at vertices of
    // both displayed surfaces, independent of the worker's choice of π* axes.
    let (basis, row) = data.orbitals.row(Spin::Alpha, 5).unwrap();
    let field = OrbitalField::new(basis, row, &xyz).unwrap();
    for (column, spin) in [(0, Spin::Alpha), (1, Spin::Beta)] {
        let request = (spin == Spin::Beta).then_some((column, 5));
        let (id, cancel) = studio.orbitals.begin(source, request);
        studio.finish_orbital(id, data.clone().preview(request, ISO, &cancel));
        assert_eq!(studio.selected_orbital(), Some((column, 5)));
        let surface = studio.visible_orbital().unwrap();
        assert_eq!(surface.figure.orbital.spin, spin);
        assert_eq!(surface.figure.orbital.index, 5);
        for mesh in &*surface.meshes.0 {
            for target in [ISO, -ISO] {
                assert!(
                    mesh.triangles
                        .iter()
                        .zip(&mesh.positive)
                        .any(|(face, &positive)| {
                            positive == (target > 0.)
                                && (field.value(mesh.positions[face[0] as usize]) - target).abs()
                                    < ISO * 0.01
                        }),
                    "{spin:?} has no matching surface at {target} in the original Å frame"
                );
            }
        }
    }
}

#[cfg(feature = "xtb")]
#[tokio::test]
async fn alternating_orbitals_reuses_both_meshes_for_the_same_frame_and_isovalue() {
    let (mut app, _) = App::new();
    let mut studio = atom_studio();
    studio.page = InspectorPage::Compute;
    let source = studio.orbital_source();
    let data = spectrum();
    let [homo, lumo] = [1, 2].map(|level| {
        let pick = Some((0, level));
        let (id, cancel) = studio.orbitals.begin(source, pick);
        studio.finish_orbital(id, data.clone().preview(pick, ISO, &cancel));
        studio.visible_orbital().unwrap().meshes.0.clone()
    });
    app.tab.studio3d = Some(Box::new(studio));
    for (level, meshes) in [(1, &homo), (2, &lumo), (1, &homo)] {
        let _ = app.studio3d_action(Action::SelectOrbital(0, level));
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert!(!studio.orbital_running());
        assert_eq!(studio.selected_orbital(), Some((0, level)));
        assert!(Arc::ptr_eq(
            &studio.visible_orbital().unwrap().meshes.0,
            meshes
        ));
    }
    // The same index in a different spin channel is a different request.
    let _ = app.studio3d_action(Action::SelectOrbital(1, 2));
    assert!(app.tab.studio3d.as_ref().unwrap().orbital_running());
    let _ = app.studio3d_action(Action::CancelOrbitals);
    let _ = app.studio3d_action(Action::SelectOrbital(0, 1));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.orbital_error().is_none());
    assert!(Arc::ptr_eq(
        &studio.visible_orbital().unwrap().meshes.0,
        &homo
    ));
    let _ = app.studio3d_action(Action::SetOrbitalIsovalue(0));
    assert!(app.tab.studio3d.as_ref().unwrap().orbital_running());
    let _ = app.studio3d_action(Action::CancelOrbitals);
    let _ = app.studio3d_action(Action::SelectOrbital(0, 1));
    assert!(app.tab.studio3d.as_ref().unwrap().orbital_running());
    let _ = app.studio3d_action(Action::CancelOrbitals);
    let _ = app.studio3d_action(Action::SetOrbitalIsovalue(1));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.orbital_isovalue(), ISO);
    assert!(Arc::ptr_eq(
        &studio.visible_orbital().unwrap().meshes.0,
        &homo
    ));
    assert!(!studio.is_dirty() && !studio.can_undo());
}
