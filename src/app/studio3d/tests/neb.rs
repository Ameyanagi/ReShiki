//! Studio-level coverage for the endpoint controls and background calculation lifecycle.
use super::super::{
    Action, ComputeTask, InspectorPage, NebEndpoint, Preset, Studio, StudioDocument, Tool,
    persistence::StudioImport,
};
use crate::app::{App, Message};
use iced::futures::StreamExt;

fn setup() -> App {
    let (mut app, _) = App::new();
    for action in [
        Action::OpenNewTab,
        Action::LoadPreset(Preset::Ethanol),
        Action::SelectPage(InspectorPage::Compute),
        Action::SetComputeTask(ComputeTask::Neb),
    ] {
        let _ = app.studio3d_action(action);
    }
    app
}

fn studio(app: &App) -> &Studio {
    app.tab.studio3d.as_deref().unwrap()
}

fn move_oxygen(app: &mut App) {
    let _ = app.studio3d_action(Action::SelectAtomFromList(2));
    let _ = app.studio3d_action(Action::NudgeSelected([0., 0.4, 0.]));
}

async fn finish(app: &mut App, action: Action) -> Message {
    let task = app.studio3d_action(action);
    assert_eq!(
        studio(app).compute_running_task,
        Some(ComputeTask::Neb),
        "{}",
        studio(app).status
    );
    let mut stream = iced_runtime::task::into_stream(task).expect("calculation must start");
    let Some(iced_runtime::Action::Output(message)) = stream.next().await else {
        panic!("missing completion")
    };
    message
}

#[test]
fn creating_a_product_copy_keeps_the_original_editable_and_independent() {
    let mut app = setup();
    let source_id = app.tab.id;
    let source = studio(&app).structure.clone();
    let _ = app.studio3d_action(Action::SetNebReactant);
    let _ = app.studio3d_action(Action::CreateNebProductTab);
    let product_id = app.tab.id;
    assert_ne!(source_id, product_id);
    let copy = studio(&app);
    assert!(copy.origin.is_none());
    assert!(copy.saved_path.is_none());
    assert_eq!(copy.tool, Tool::Move);
    assert_eq!(copy.page, InspectorPage::Compute);
    assert_eq!(copy.compute.task, ComputeTask::Neb);
    assert_eq!(copy.neb_reactant.as_ref(), Some(&source));
    assert_eq!(copy.structure.atoms, source.atoms);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    assert_eq!(studio(&app).neb_setup(), Ok(9));
    let product = studio(&app).structure.clone();
    assert_ne!(source.atoms, product.atoms);
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).structure.atoms, source.atoms);
    assert_eq!(studio(&app).neb_product.as_ref(), Some(&product));
    let _ = app.studio3d_action(Action::Redo);
    let index = app.strip().position(|tab| tab.id == source_id).unwrap();
    app.select_tab(index);
    assert_eq!(studio(&app).structure, source);
    assert!(studio(&app).neb_product.is_none());
    let _ = app.studio3d_action(Action::CaptureNebTab(product_id, NebEndpoint::Product));
    assert_eq!(studio(&app).neb_product.as_ref(), Some(&product));
    assert_eq!(studio(&app).structure, source);
    assert_eq!(studio(&app).neb_setup(), Ok(9));
    let _ = app.studio3d_action(Action::SwapNebEndpoints);
    assert_eq!(studio(&app).neb_product.as_ref(), Some(&source));
    assert_eq!(studio(&app).neb_reactant.as_ref(), Some(&product));
    let _ = app.studio3d_action(Action::ClearNebEndpoints);
    assert!(!studio(&app).has_neb_endpoints());
}

#[test]
fn linked_sources_with_the_same_formula_show_only_the_live_drawing_name() {
    use super::super::NebSource;
    let mut app = setup();
    let target = app.tab.id;
    let (water, _) =
        reshiki::crystal::read("xyz", "3\nwater\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n").unwrap();
    let [first, second] = ["Water A.xyz", "Water B.xyz"].map(|name| {
        app.add_tab();
        // An imported XYZ has a display name but no writable drawing path.
        app.show_opened(water.clone(), None);
        app.tab.untitled_name = Some(name.into());
        let drawing = app.tab.id;
        let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
        let number = app.tab_index(app.tab.id).unwrap() + 1;
        (drawing, number, app.tab.label())
    });
    assert_eq!(first.2, second.2);
    app.select_tab(app.tab_index(target).unwrap());
    let _ = app.studio3d_action(Action::ToggleNebSources);
    let labels = |app: &App| {
        app.neb_sources()
            .into_iter()
            .filter_map(|source| match source {
                NebSource::Studio(_, label) => Some(label),
                NebSource::Drawing(..) => None,
            })
            .collect::<Vec<_>>()
    };
    let a = format!("{} · {}", first.1, first.2);
    let b = format!("{} · {}", second.1, second.2);
    assert_eq!(
        labels(&app),
        [format!("{a} · Water A.xyz"), format!("{b} · Water B.xyz")]
    );

    // Save As keeps the link. Opening another file in the same tab retires it.
    app.in_tab(first.0, |app| {
        app.tab.untitled_name = None;
        app.tab.path = Some("folder/renamed.rsk".into());
    })
    .unwrap();
    app.in_tab(second.0, |app| {
        app.show_opened(water, Some("other.rsk".into()));
    })
    .unwrap();
    assert_eq!(labels(&app), [format!("{a} · renamed.rsk"), b]);
}

#[test]
fn another_tabs_periodic_preview_captures_exactly_what_apply_would_commit() {
    use super::super::NebSource;
    use super::{ComputeConfig, run_local_calculation};
    let mut app = setup();
    let target = app.tab.id;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::NaCl));
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
    let source = app.tab.id;
    let original = studio(&app).structure.clone();
    let mut result = run_local_calculation(
        &original,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    let mut displaced = result.frames[0].clone();
    displaced.coords[0][0] += 0.2;
    result.frames.push(displaced);
    let tab = app.tab.studio3d.as_deref_mut().unwrap();
    tab.compute_source_state_id = Some(tab.geometry_state_id);
    tab.compute_result = Some(result);
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));

    let index = app.strip().position(|t| t.id == target).unwrap();
    app.select_tab(index);
    let _ = app.studio3d_action(Action::ToggleNebSources);
    assert!(app.neb_sources().iter().any(|s| matches!(s,
        NebSource::Studio(id, label) if *id == source && label.contains("frame 2"))));
    let _ = app.studio3d_action(Action::CaptureNebTab(source, NebEndpoint::Product));
    let captured = studio(&app).neb_product.clone().unwrap();
    assert!(!studio(&app).choosing_neb_source());
    let index = app.strip().position(|t| t.id == source).unwrap();
    app.select_tab(index);
    assert_eq!(studio(&app).structure, original);
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    assert_eq!(studio(&app).structure, captured);
    assert_eq!(captured.space_group.as_deref(), Some("P1 (modified)"));
}

#[test]
fn changing_path_inputs_leaves_a_separate_scan_running() {
    let mut app = setup();
    let tab = app.tab.studio3d.as_deref_mut().unwrap();
    // A scan runs independently of the selected task in the inspector.
    tab.compute_running_task = Some(ComputeTask::Neb);
    tab.compute_is_scan = true;
    let cancel = tab.compute_job.start();
    tab.status = "Running relaxed scan…".into();
    let _ = app.studio3d_action(Action::SetNebImages("7".into()));
    assert_eq!(studio(&app).status, "Running relaxed scan…");
    let _ = app.studio3d_action(Action::SetNebReactant);
    assert!(studio(&app).compute_job.running());
    assert!(!cancel.flag.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn missing_or_duplicate_endpoints_and_bad_image_counts_block_preview_and_run() {
    let mut app = setup();
    for action in [
        Action::ClearNebEndpoints,
        Action::SetNebReactant,
        Action::SetNebProduct,
    ] {
        let _ = app.studio3d_action(action);
        for run in [
            Action::PreviewNebIdpp,
            Action::RunCompute,
            Action::RunLocalPreview,
        ] {
            let _ = app.studio3d_action(run);
            assert!(!studio(&app).compute_job.running());
            assert!(studio(&app).compute_result.is_none());
        }
    }
    assert!(
        studio(&app)
            .neb_setup()
            .unwrap_err()
            .contains("same geometry")
    );
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    for count in ["", "4", "20", "5.5", "x"] {
        let _ = app.studio3d_action(Action::SetNebImages(count.into()));
        assert!(studio(&app).neb_setup().unwrap_err().contains("5–19"));
        let _ = app.studio3d_action(Action::PreviewNebIdpp);
        assert!(!studio(&app).compute_job.running());
    }
    for n in [5, 8, 19] {
        let _ = app.studio3d_action(Action::SetNebImages(n.to_string()));
        assert_eq!(studio(&app).neb_setup(), Ok(n));
    }
}

#[tokio::test]
async fn idpp_preview_returns_geometry_only_and_captures_the_visible_frame() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    // The geometric preview does not need a supported energy engine.
    let _ = app.studio3d_action(Action::SetBackendFamily(super::super::BackendFamily::Mlip));
    let _ = app.studio3d_action(Action::SetMlipModel(super::super::MlipModel::UmaS1p1));
    let _ = app.studio3d_action(Action::RunCompute);
    assert!(!studio(&app).compute_job.running());
    let done = finish(&mut app, Action::PreviewNebIdpp).await;
    let _ = app.update(done);
    let s = studio(&app);
    assert!(!s.compute_job.running());
    assert!(
        s.neb_summary.as_ref().is_some_and(|n| n.is_idpp_only),
        "{}",
        s.status
    );
    let res = s.compute_result.as_ref().unwrap();
    assert_eq!(res.frames.len(), 9);
    assert!(
        res.frames
            .iter()
            .all(|f| f.energy_ev.is_none() && f.delta_e_ev.is_none())
    );
    let frame = res.current_frame().unwrap().coords.clone();
    let working = s.structure.clone();
    let _ = app.studio3d_action(Action::ScrubTrajectory(0));
    assert!(studio(&app).status.contains("image 1 of 9"));
    let _ = app.studio3d_action(Action::JumpToNebTs);
    assert!(studio(&app).status.contains("Image 5"));
    let _ = app.studio3d_action(Action::SetNebProduct);
    let s = studio(&app);
    assert_eq!(s.structure, working);
    assert!(s.compute_result.is_none());
    assert_eq!(
        s.neb_product
            .as_ref()
            .unwrap()
            .atoms
            .iter()
            .map(|a| a.xyz)
            .collect::<Vec<_>>(),
        frame
    );
}

#[tokio::test]
async fn idpp_alignment_and_overlay_use_image_numbers_from_the_result() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    let done = finish(&mut app, Action::PreviewNebIdpp).await;
    let _ = app.update(done);

    // Choosing the next task must not relabel the current path.
    let _ = app.studio3d_action(Action::SetComputeTask(ComputeTask::GeometryOpt));
    let _ = app.studio3d_action(Action::SetReferenceFromFrame0);
    let s = studio(&app);
    assert_eq!(s.reference_overlay.as_ref().unwrap().label, "Image #1");
    assert!(s.status.contains("Image #1"));
    assert_eq!(s.neb_summary.as_ref().unwrap().energy_label(4, 2), "—");
    for (index, number) in [(4, 5), (8, 9)] {
        let _ = app.studio3d_action(Action::ScrubTrajectory(index));
        let _ = app.studio3d_action(Action::AlignFrameToStart);
        assert!(
            studio(&app)
                .status
                .starts_with(&format!("Aligned image {number} to start"))
        );
    }
    let mut trajectory = studio(&app).compute_result.clone().unwrap();
    trajectory.task = ComputeTask::GeometryOpt;
    assert_eq!(trajectory.frame_label(0), "frame 1");
    assert_eq!(trajectory.frame_label(8), "frame 9");
}

async fn two_tab_preview() -> App {
    let mut app = setup();
    let target = app.tab.id;
    let _ = app.studio3d_action(Action::SetNebReactant);
    let _ = app.studio3d_action(Action::CreateNebProductTab);
    move_oxygen(&mut app);
    let product = app.tab.id;
    app.select_tab(app.tab_index(target).unwrap());
    let _ = app.studio3d_action(Action::CaptureNebTab(product, NebEndpoint::Product));
    let _ = app.studio3d_action(Action::SetNebImages("5".into()));
    let preview = finish(&mut app, Action::PreviewNebIdpp).await;
    let _ = app.update(preview);
    assert!(studio(&app).neb_summary.as_ref().unwrap().is_idpp_only);
    app
}

#[tokio::test]
async fn canceling_a_band_keeps_the_displayed_preview_applicable() {
    let mut app = two_tab_preview().await;
    let initial = studio(&app).structure.clone();
    let midpoint = studio(&app).neb_snapshot();
    assert_ne!(midpoint, initial);
    let pending = finish(&mut app, Action::RunLocalPreview).await;
    let _ = app.studio3d_action(Action::CancelCompute);
    let _ = app.update(pending);
    assert!(studio(&app).neb_summary.as_ref().unwrap().is_idpp_only);
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    assert_eq!(studio(&app).structure, midpoint);

    // A different task can also be canceled while this path is still visible.
    let _ = app.studio3d_action(Action::SetComputeTask(ComputeTask::GeometryOpt));
    let _run = app.studio3d_action(Action::RunLocalPreview);
    assert!(studio(&app).compute_job.running());
    let _ = app.studio3d_action(Action::CancelCompute);
    let _ = app.studio3d_action(Action::RevertTrajectory);
    assert_eq!(studio(&app).structure, initial);
}

#[tokio::test]
async fn a_running_band_allows_scrubbing_but_keeps_the_previous_images_read_only() {
    let mut app = two_tab_preview().await;
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    let applied = studio(&app).structure.clone();
    let pending = finish(&mut app, Action::RunLocalPreview).await;
    let _ = app.studio3d_action(Action::ScrubTrajectory(1));
    let s = studio(&app);
    assert_eq!(s.compute_result.as_ref().unwrap().active_frame, 1);
    let inspected = s.neb_snapshot();
    let preview_status = s.status.clone();
    assert_ne!(applied, inspected);
    for action in [
        Action::RevertTrajectory,
        Action::ApplyTrajectoryFrame,
        Action::AlignFrameToStart,
    ] {
        let _ = app.studio3d_action(action);
        assert_eq!(studio(&app).structure, applied);
        assert_eq!(studio(&app).neb_snapshot(), inspected);
        assert_eq!(studio(&app).status, preview_status);
    }
    let _ = app.update(pending);
    let s = studio(&app);
    assert!(
        !s.neb_summary.as_ref().unwrap().is_idpp_only,
        "{}",
        s.status
    );
    assert!(s.pre_apply_structure.is_none());
    assert_eq!(s.structure, applied);
    let _ = app.studio3d_action(Action::SetNebImages("7".into()));
    assert!(studio(&app).compute_result.is_none());
    assert!(studio(&app).status.contains("image count changed"));
}

#[tokio::test]
async fn changing_either_endpoint_or_image_count_rejects_a_late_completion() {
    for change in [
        Action::ClearNebEndpoints,
        Action::SwapNebEndpoints,
        Action::SetNebProduct,
        Action::SetNebReactant,
        Action::SetNebImages("7".into()),
    ] {
        let mut app = setup();
        let _ = app.studio3d_action(Action::SetNebReactant);
        move_oxygen(&mut app);
        let _ = app.studio3d_action(Action::SetNebProduct);
        let done = finish(&mut app, Action::PreviewNebIdpp).await;
        let changes_count = matches!(change, Action::SetNebImages(_));
        let _ = app.studio3d_action(change);
        if changes_count {
            assert!(studio(&app).status.contains("NEB canceled"));
        }
        assert!(!studio(&app).compute_job.running());
        let _ = app.update(done);
        assert!(studio(&app).neb_summary.is_none());
        assert!(studio(&app).compute_result.is_none());
    }
}

#[tokio::test]
async fn background_path_completion_leaves_the_inspector_alone() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    let _ = app.studio3d_action(Action::ToggleSection("Calculation Results"));
    let source = app.tab.id;
    let message = finish(&mut app, Action::PreviewNebIdpp).await;
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
    let destination = app.tab.id;
    assert_ne!(source, destination);
    let _ = app.update(message);
    assert_eq!(app.tab.id, destination);
    assert!(studio(&app).compute_result.is_none());
    app.select_tab(app.tab_index(source).unwrap());
    assert!(studio(&app).showing_neb_images());
    assert!(
        studio(&app)
            .collapsed_sections
            .contains("Calculation Results")
    );
}

#[tokio::test]
async fn a_calculated_band_supplies_energies_and_ignores_a_superseded_result() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    let _ = app.studio3d_action(Action::SetNebImages("5".into()));
    let old = finish(&mut app, Action::RunLocalPreview).await;
    let _ = app.studio3d_action(Action::SwapNebEndpoints);
    let fresh = finish(&mut app, Action::RunLocalPreview).await;
    let _ = app.update(old);
    assert!(studio(&app).compute_job.running());
    assert!(studio(&app).neb_summary.is_none());
    let _ = app.update(fresh);
    let s = studio(&app);
    let summary = s
        .neb_summary
        .as_ref()
        .unwrap_or_else(|| panic!("{}", s.status));
    assert!(!summary.is_idpp_only);
    assert_eq!(summary.energies_kcal.len(), 5);
    assert!(s.status.contains(&summary.barrier_label()));
    let converged = s.compute_result.as_ref().unwrap().converged;
    assert_eq!(s.status.contains("Not converged"), !converged);
    assert!(
        summary
            .target_label()
            .starts_with("Highest interior image ")
    );

    // A saved IRC may point at a particular geometry rather than an energy maximum.
    let mut saved = summary.clone();
    saved.energies_kcal = vec![0., 1.25, 2.5, -1., 3.];
    saved.ts_image = 2;
    assert_eq!(saved.target_label(), "Highest interior image 3");
    assert!(!saved.has_ts_guess());
    assert_eq!(saved.energy_label(1, 2), "+1.25 kcal/mol");
    saved.energies_kcal[4] = 2.5;
    assert_eq!(saved.barriers_kcal(), None);
    saved.ts_image = 1;
    assert_eq!(saved.target_label(), "Saved path · Image 2");
}

#[test]
fn product_file_validation_preserves_a_previously_captured_endpoint() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    let before = studio(&app).neb_product.clone();
    let mut doc = StudioDocument::from_studio(studio(&app));
    doc.format = "unrecognized".into();
    let text = doc.to_json_pretty().unwrap();
    let _ = app.studio3d_action(Action::ImportedNebProduct(
        app.tab.id,
        Ok(Some(StudioImport::Native("bad.rsk3d".into(), text))),
    ));
    assert_eq!(studio(&app).neb_product, before);
    assert!(studio(&app).status.contains("Unsupported"));
}

#[test]
fn one_charge_state_is_required_for_the_band_but_formal_charges_can_move() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let _ = app.studio3d_action(Action::SetNebProduct);
    assert_eq!(studio(&app).neb_setup(), Ok(9));

    let _ = app.studio3d_action(Action::SelectAtomFromList(2));
    let _ = app.studio3d_action(Action::SetAtomCharge(-1));
    assert!(
        studio(&app)
            .neb_setup()
            .unwrap_err()
            .contains("Working structure")
    );
    let _ = app.studio3d_action(Action::RunLocalPreview);
    assert!(!studio(&app).compute_job.running());
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).neb_setup(), Ok(9));

    let _ = app.studio3d_action(Action::Redo);
    let _ = app.studio3d_action(Action::SetNebProduct);
    let _ = app.studio3d_action(Action::Undo);
    assert!(
        studio(&app)
            .neb_setup()
            .unwrap_err()
            .contains("same total charge")
    );
    let _ = app.studio3d_action(Action::Redo);
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::SetAtomCharge(1));
    let _ = app.studio3d_action(Action::SetNebProduct);
    assert_eq!(studio(&app).neb_setup(), Ok(9));
}

#[test]
fn captured_pair_opens_from_a_blank_or_unrelated_tab_without_replacing_it() {
    let mut app = setup();
    let r = app.tab.id;
    let reactant = studio(&app).structure.clone();
    let _ = app.studio3d_action(Action::SetNebReactant);
    let _ = app.studio3d_action(Action::CreateNebProductTab);
    let p = app.tab.id;
    move_oxygen(&mut app);
    let product = studio(&app).structure.clone();
    for blank in [true, false] {
        let _ = app.studio3d_action(Action::OpenNewTab);
        if !blank {
            let _ = app.studio3d_action(Action::LoadPreset(Preset::Caffeine));
        }
        let parent = app.tab.id;
        let original = studio(&app).structure.clone();
        let history = studio(&app).undo_stack.len();
        for (id, endpoint) in [(r, NebEndpoint::Reactant), (p, NebEndpoint::Product)] {
            let _ = app.studio3d_action(Action::CaptureNebTab(id, endpoint));
        }
        assert!(studio(&app).neb_setup().is_err());
        let _ = app.studio3d_action(Action::OpenNebPair);
        assert_ne!(app.tab.id, parent);
        let path = studio(&app);
        assert_eq!(path.structure.atoms, reactant.atoms);
        assert_eq!(path.neb_product.as_ref(), Some(&product));
        assert_eq!(path.neb_setup(), Ok(9));
        assert_eq!(path.compute.task, ComputeTask::Neb);
        assert!(path.origin.is_none() && !path.can_undo());
        let old = app
            .strip()
            .find(|t| t.id == parent)
            .unwrap()
            .studio3d
            .as_deref()
            .unwrap();
        assert_eq!(old.structure, original);
        assert_eq!(old.undo_stack.len(), history);
        assert_eq!(old.neb_reactant.as_ref(), Some(&reactant));
        assert_eq!(old.neb_product.as_ref(), Some(&product));
    }
}

#[test]
fn isotope_labels_must_match_at_each_atom_number() {
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebReactant);
    move_oxygen(&mut app);
    let mut product = studio(&app).structure.clone();
    product.atoms[1].isotope = Some(13);
    let s = app.tab.studio3d.as_deref_mut().unwrap();
    s.capture_neb_endpoint(NebEndpoint::Product, product);
    assert!(
        s.neb_setup()
            .unwrap_err()
            .contains("Isotope mismatch at atom #2")
    );
    let mut reactant = s.neb_reactant.clone().unwrap();
    reactant.atoms[1].isotope = Some(13);
    s.capture_neb_endpoint(NebEndpoint::Reactant, reactant);
    assert!(
        s.neb_setup()
            .unwrap_err()
            .contains("Isotope mismatch at atom #2")
    );
    let _ = app.studio3d_action(Action::OpenNebPair);
    assert_eq!(studio(&app).neb_setup(), Ok(9));
    assert_eq!(studio(&app).structure.atoms[1].isotope, Some(13));
}

#[test]
fn periodic_input_uses_the_captured_moments_until_recapture() {
    use super::super::InputFormat;
    let mut app = setup();
    let _ = app.studio3d_action(Action::SetNebProduct);
    move_oxygen(&mut app);
    for action in [
        Action::SetNebReactant,
        Action::OpenNebInInput,
        Action::SetInputFormat(InputFormat::Vasp),
        Action::SetNebInputMode(false),
        Action::SetSpinInput("1.5".into()),
        Action::ApplySelectedSpin,
    ] {
        let _ = app.studio3d_action(action);
    }
    let files = studio(&app).generated_input_files().unwrap();
    assert!(files[1].text.contains("MAGMOM"), "{}", studio(&app).status);
    let _ = app.studio3d_action(Action::SetNebInputMode(true));
    let s = studio(&app);
    assert_eq!(s.input_endpoints().unwrap().0.atoms[2].magmom, 0.);
    assert!(
        !s.generated_input_files().unwrap()[0]
            .text
            .contains("MAGMOM")
    );
    let _ = app.studio3d_action(Action::SetNebReactant);
    let _ = app.studio3d_action(Action::OpenNebInInput);
    let s = studio(&app);
    assert_eq!(s.input_endpoints().unwrap().0.atoms[2].magmom, 1.5);
    let files = s.generated_input_files().unwrap();
    assert!(files[0].text.contains("MAGMOM"));
    assert!(
        files[0]
            .warnings
            .iter()
            .any(|w| w.contains("different magnetic moments"))
    );
}

#[tokio::test]
async fn undo_restores_neb_images_only_while_the_path_is_current() {
    let mut app = two_tab_preview().await;
    let initial = studio(&app).structure.clone();
    let midpoint = studio(&app).neb_snapshot();
    let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
    assert_eq!(studio(&app).structure, midpoint);
    let _ = app.studio3d_action(Action::Undo);
    let restored = studio(&app);
    assert_eq!(restored.structure, initial);
    assert_eq!(restored.neb_snapshot(), midpoint);
    assert!(restored.neb_summary.as_ref().unwrap().is_idpp_only);
    assert_eq!(
        restored.compute_result.as_ref().unwrap().frame_status(),
        "Image 3 of 5 · Preview"
    );
    let _ = app.studio3d_action(Action::Redo);
    assert_eq!(studio(&app).structure, midpoint);
    let _ = app.studio3d_action(Action::SetNebImages("7".into()));
    let _ = app.studio3d_action(Action::Undo);
    assert_eq!(studio(&app).structure, initial);
    assert!(studio(&app).compute_result.is_none());
    assert!(studio(&app).neb_summary.is_none());
}
