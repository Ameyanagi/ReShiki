mod group_controls;

use super::*;
use crate::app::studio3d::{BuildPalette, FragmentCategory, FragmentKind, LabelMode, Structure};
use iced::advanced::{
    clipboard, mouse,
    renderer::Headless,
    widget::{Id, Operation},
};
use iced::{Event, Rectangle, Size};
use iced_runtime::{UserInterface, user_interface::Cache};

fn click_mlip_label(
    ui: &mut UserInterface<'_, Action, iced::Theme, iced::Renderer>,
    renderer: &mut iced::Renderer,
    size: Size,
    labels: &HudText,
    label: &str,
) -> Vec<Action> {
    let bounds = labels
        .0
        .iter()
        .rev()
        .find(|(name, _)| name == label)
        .unwrap_or_else(|| panic!("missing model option {label}"))
        .1;
    assert!(bounds.width > 0. && bounds.is_within(&Rectangle::with_size(size)));
    let mut actions = Vec::new();
    let _ = ui.update(
        &[
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
        mouse::Cursor::Available(bounds.center()),
        renderer,
        &mut clipboard::Null,
        &mut actions,
    );
    actions
}

#[tokio::test]
async fn unavailable_ml_models_ignore_clicks_but_worker_setup_and_preview_stay_reachable() {
    use crate::app::studio3d::compute::MlipModel;
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mlip = ModelControls::default();
    for (preset, charge) in [
        (Preset::Ethanol, 1),
        (Preset::Pt111Slab, 1),
        (Preset::Silicon, 0),
    ] {
        let mut studio = Studio::new(None, Structure::preset(preset), None, None, [1; 3]);
        // A net charge rules out OMat even when the checkpoint is installed.
        studio.structure.atoms[0].charge = charge;
        // Even on machines with a worker installed, a missing custom command is unavailable.
        studio
            .compute
            .set_mlip_model_for(MlipModel::UmaS1p1, studio.structure.cell.is_some());
        studio.compute.worker_cmd.clear();
        studio.mlip_models_open = true;
        let size = Size::new(306., 1100.);
        let mut ui = UserInterface::build(
            compute::mlip_picker(&studio, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let mut click =
            |label: &str| click_mlip_label(&mut ui, &mut renderer, size, &labels, label);
        if charge == 0 {
            let actions = click("PET-OAM-L");
            let (_, reason) = studio
                .compute
                .mlip_model_options(true)
                .find(|(model, _)| *model == MlipModel::PetOamL)
                .unwrap();
            if reason.is_none() {
                assert!(labels.0.iter().any(|(name, _)| name == "Native Rust"));
                assert!(matches!(
                    &*actions,
                    [Action::SetMlipModel(MlipModel::PetOamL)]
                ));
            } else {
                assert!(actions.is_empty());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let get = format!("Get · {} MB", reshiki::mlip_download::PET.size_mb());
                if reason == Some(MlipModel::WEIGHTS_REQUIRED) {
                    assert!(
                        matches!(&*click(&get), [Action::DownloadMlip(id)] if id == "pet-oam-l")
                    );
                } else {
                    assert!(!labels.0.iter().any(|(label, _)| label == &get));
                }
                if reason == Some(MlipModel::PET_OVERRIDE_INVALID) {
                    assert!(labels.0.iter().any(|(label, _)| label.contains("unset it")));
                }
                if reason.is_none() {
                    let disabled = ModelControls {
                        pet_disabled: true,
                        ..mlip
                    };
                    let mut ui = UserInterface::build(
                        compute::mlip_picker(&studio, disabled),
                        size,
                        Cache::new(),
                        &mut renderer,
                    );
                    let mut labels = HudText::default();
                    ui.operate(&renderer, &mut labels);
                    assert!(labels.0.iter().any(|(name, _)| name == "Disabled"));
                    assert!(
                        click_mlip_label(&mut ui, &mut renderer, size, &labels, "PET-OAM-L")
                            .is_empty()
                    );
                    assert!(matches!(
                        &*click_mlip_label(&mut ui, &mut renderer, size, &labels, "Enable"),
                        [Action::EnablePet]
                    ));
                    assert!(!labels.0.iter().any(|(name, _)| name == &get));
                }
            }
            continue;
        }
        assert!(click("Neutral only").is_empty());
        assert!(click("Orb-v3 OMat").is_empty());
        if studio.structure.cell.is_some() {
            assert!(click("PET-OAM-L").is_empty());
        } else {
            assert!(!labels.0.iter().any(|(name, _)| name == "PET-OAM-L"));
        }
        assert!(click("UMA-S-1p1").is_empty());
        assert!(click("Custom JSONL worker").is_empty());
        assert!(matches!(
            &*click("Set up"),
            [Action::SetupMlipWorker(MlipModel::CustomStdio)]
        ));
        assert!(matches!(
            &*click("Local Preview"),
            [Action::SetMlipModel(MlipModel::LocalDemo)]
        ));
    }
}

#[cfg(all(not(target_arch = "wasm32"), any(feature = "mlip", feature = "xtb")))]
#[tokio::test]
async fn periodic_pet_download_progress_disables_another_download() {
    use crate::app::mlip::ActiveDownload;
    use reshiki::mlip_download::PET;

    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mut studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
    studio.mlip_models_open = true;
    let mlip = ModelControls {
        download: Some(&ActiveDownload {
            id: PET.id.into(),
            received: 1,
            total: 4,
            cancel: Default::default(),
            handle: None,
        }),
        ..Default::default()
    };
    let size = Size::new(306., 1100.);
    let mut ui = UserInterface::build(
        compute::mlip_picker(&studio, mlip),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut labels = HudText::default();
    ui.operate(&renderer, &mut labels);
    let message = format!("Downloading {} · 25%", PET.short_label);
    assert!(labels.0.iter().any(|(label, _)| label == &message));
    for (label, _) in &labels.0 {
        if label.starts_with("Get · ") {
            assert!(click_mlip_label(&mut ui, &mut renderer, size, &labels, label).is_empty());
        }
    }
}

#[tokio::test]
async fn periodic_pet_device_buttons_select_native_backends() {
    use crate::app::studio3d::compute::MlipModel;
    use crate::appearance::MlipDevicePref;

    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mlip = ModelControls::default();
    let mut studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
    studio.compute.set_mlip_model_for(MlipModel::PetOamL, true);
    let size = Size::new(306., 480.);
    let mut ui = UserInterface::build(
        compute::mlip_picker(&studio, mlip),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut labels = HudText::default();
    ui.operate(&renderer, &mut labels);
    assert!(
        !labels
            .0
            .iter()
            .any(|(label, _)| label.contains("Worker command"))
    );
    for (label, device) in [
        ("Auto", MlipDevicePref::Auto),
        ("Metal", MlipDevicePref::Gpu),
        ("CPU", MlipDevicePref::Cpu),
    ] {
        let actions = click_mlip_label(&mut ui, &mut renderer, size, &labels, label);
        if device == MlipDevicePref::Gpu && !cfg!(all(target_os = "macos", target_arch = "aarch64"))
        {
            assert!(actions.is_empty());
        } else {
            assert!(matches!(&*actions, [Action::SetNativeDevice(clicked)] if *clicked == device));
        }
    }
}

#[derive(Default)]
struct HudText(Vec<(String, Rectangle)>);

#[tokio::test]
async fn studio_badge_follows_the_visible_geometry_and_analysis_can_apply_the_selected_frame() {
    use super::super::{
        compute::{ComputeConfig, ComputeTask, run_local_calculation},
        handle_studio_local_action,
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let mut result = run_local_calculation(
        &studio.structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    result.executed_backend = "GFN2-xTB".into();
    result.task = ComputeTask::GeometryOpt;
    let mut optimized = result.frames[0].clone();
    optimized.coords[0][2] += 0.5;
    result.frames.push(optimized.clone());
    result.active_frame = 1;
    studio.finish_compute(studio.geometry_state_id, false, Ok(result));
    let mut labels = |s: &Studio| {
        let mut page = iced::widget::column![context_bar(s, false, None)];
        if s.page == InspectorPage::Analyze {
            page = page.push(container(analyze::analyze_page(s)).width(310));
        }
        let mut ui =
            UserInterface::build(page, Size::new(1120., 1600.), Cache::new(), &mut renderer);
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        labels
            .0
            .into_iter()
            .map(|(text, _)| text)
            .collect::<Vec<_>>()
    };
    for page in [
        InspectorPage::Compute,
        InspectorPage::Build,
        InspectorPage::Input,
        InspectorPage::Analyze,
    ] {
        handle_studio_local_action(&mut studio, Action::SelectPage(page));
        let shown = labels(&studio);
        assert_eq!(
            shown.iter().any(|s| s.contains("GFN2-xTB #2")),
            page == InspectorPage::Compute,
            "{page:?}: {shown:?}"
        );
        if page == InspectorPage::Analyze {
            assert!(shown.iter().any(|s| s == "Apply frame 2"));
        }
    }
    handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
    assert_eq!(studio.structure.atoms[0].xyz, optimized.coords[0]);
    let shown = labels(&studio);
    assert!(shown.iter().any(|s| s.contains("GFN2-xTB #2")));
    assert!(!shown.iter().any(|s| s == "Apply frame 2"));
}

#[tokio::test]
async fn conformer_labels_distinguish_all_atom_displacement_from_the_table_fit() {
    use super::super::{
        compute::{ComputeConfig, ComputeTask, run_local_calculation},
        ensemble::{ConformerEnsemble, ConformerEntry},
        handle_studio_local_action,
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mlip = ModelControls::default();
    let mut water = Structure::empty();
    water.add_atom("O", [0.; 3], None);
    water.add_atom("H", [0.96, 0., 0.], Some(0));
    water.add_atom("H", [-0.24, 0.93, 0.], Some(0));
    for (structure, header, kind) in [
        (
            Structure::preset(Preset::Ethanol),
            "Heavy RMSD",
            "Heavy-atom",
        ),
        (water, "All RMSD", "All-atom"),
    ] {
        let mut studio = Studio::new(None, structure, None, None, [1; 3]);
        let mut result = run_local_calculation(
            &studio.structure,
            &ComputeConfig {
                task: ComputeTask::SinglePoint,
                ..Default::default()
            },
        );
        result.task = ComputeTask::Conformers;
        result.converged = false;
        result.executed_backend = "Local Preview · Conformers".into();
        let mut second = result.frames[0].clone();
        let h = studio
            .structure
            .atoms
            .iter()
            .position(|a| a.element == "H")
            .unwrap();
        second.coords[h][0] += 0.4;
        result.frames.push(second);
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        studio.conformer_ensemble = Some(ConformerEnsemble {
            backend_label: "Local Preview".into(),
            temperature_k: 298.,
            rotatable_bonds: 0,
            generated_starts: 2,
            entries: (0..2)
                .map(|i| ConformerEntry {
                    rank: i + 1,
                    frame_index: i,
                    rel_kcal: 0.,
                    boltzmann_pct: 50.,
                    rmsd_to_best_ang: 0.,
                    converged: i == 0,
                })
                .collect(),
        });
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
        handle_studio_local_action(&mut studio, Action::CompareConformerToBest);
        let rmsd = studio
            .frame_displacement(studio.compute_result.as_ref().unwrap())
            .unwrap()
            .0;
        assert!(rmsd > 0.01);
        let expected = if kind == "Heavy-atom" { 0. } else { rmsd };
        let mut ui = UserInterface::build(
            container(compute_page(&studio, mlip)).width(310),
            Size::new(310., 2400.),
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        assert!(
            labels
                .0
                .iter()
                .any(|(s, _)| s.contains("Local Preview strain energies")
                    && s.contains("Step limit reached"))
        );
        for label in [
            "All-atom RMSD vs #1",
            header,
            "ΔE (#2)",
            "#2*",
            "Weight",
            &format!("#2 vs #1 · {kind} RMSD {expected:.3} Å"),
        ] {
            assert!(
                labels.0.iter().any(|(s, _)| s == label),
                "missing {label}: {:?}",
                labels.0
            );
        }
    }
}

#[tokio::test]
async fn single_point_energy_matches_the_completed_backend_in_the_badge_and_card() {
    use super::super::compute::{ComputeConfig, ComputeTask, run_local_calculation};
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    let mlip = ModelControls::default();
    let mut result = run_local_calculation(
        &studio.structure,
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..ComputeConfig::default()
        },
    );
    // Editing the next task must not switch this result back to relative energy.
    studio.compute.task = ComputeTask::GeometryOpt;
    for (backend, ev, row, value, badge) in [
        (
            "OrbMol-v2 · CPU",
            -427.123456,
            "Energy",
            "-427.123456 eV",
            "OrbMol-v2 · E -427.123456 eV",
        ),
        (
            "Local Preview (Harmonic+LJ)",
            0.123456,
            "Preview strain energy",
            "0.123 eV",
            "Preview strain · 0.123 eV",
        ),
    ] {
        result.executed_backend = backend.into();
        result.frames[0].energy_ev = Some(ev);
        assert!(!compute::show_convergence_chart(&result));
        studio.compute_result = Some(result.clone());
        let mut ui = UserInterface::build(
            iced::widget::column![
                context_bar(&studio, false, None),
                container(compute_page(&studio, mlip)).width(360)
            ],
            Size::new(1280., 1400.),
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        for expected in [row, value, badge, "Max force", "Force vectors"] {
            assert!(
                labels.0.iter().any(|(label, _)| label == expected),
                "missing {expected}: {:?}",
                labels.0
            );
        }
        assert!(labels.0.iter().all(|(label, _)| !label.contains("ΔE")));
    }
    result.task = ComputeTask::Frequencies;
    assert!(!compute::show_convergence_chart(&result));
    result.frames.push(result.frames[0].clone());
    for task in [
        ComputeTask::GeometryOpt,
        ComputeTask::Frequencies,
        ComputeTask::MolecularDynamics,
    ] {
        result.task = task;
        assert!(result.single_point_energy().is_none());
        assert!(compute::show_convergence_chart(&result));
    }
}

impl Operation for HudText {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        visit(self);
    }

    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, label: &str) {
        self.0.push((label.to_owned(), bounds));
    }
}

#[tokio::test]
async fn studio_gxtb_picker_handles_odd_electrons_and_unsupported_elements() {
    use crate::app::studio3d::compute::{BackendFamily, ComputeTask, MlipModel, XtbMethod};
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mlip = ModelControls::default();
    let size = Size::new(306., 880.);
    for (metal, supported) in [("Au", true), ("Lr", true), ("Rf", false)] {
        let mut structure = Structure::empty();
        structure.add_atom(metal, [0.; 3], None);
        let mut studio = Studio::new(None, structure, None, None, [1; 3]);
        studio.compute.family = BackendFamily::Xtb;
        studio.compute.mlip_model = MlipModel::OrbV3Omat;
        studio.compute.task = ComputeTask::SinglePoint;
        assert_eq!(studio.compute.xtb_method, XtbMethod::Gfn2Xtb);
        let mut ui = UserInterface::build(
            compute_page(&studio, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        if metal == "Au" {
            assert!(
                labels
                    .0
                    .iter()
                    .any(|(s, _)| s.contains("79 e⁻ · Doublet (2)"))
            );
        }
        assert!(!labels.0.iter().any(|(s, _)| s.contains("spin-independent")));
        let bounds = labels.0.iter().find(|(s, _)| s == "g-xTB").unwrap().1;
        assert!(bounds.width > 0. && bounds.is_within(&Rectangle::with_size(size)));
        let mut actions = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(bounds.center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        if supported && reshiki_xtb_worker::INCLUDED {
            assert!(matches!(&*actions, [Action::SetXtbMethod(XtbMethod::GXtb)]));
        } else {
            assert!(actions.is_empty());
        }
    }
}

#[tokio::test]
async fn omat_shows_the_actual_electron_count_and_tells_doublets_apart_from_ions() {
    use crate::app::studio3d::compute::{BackendFamily, ComputeTask, MlipModel};

    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let settings = ModelControls::default();
    let mut gold = Structure::empty();
    for i in 0..13 {
        gold.add_atom("Au", [i as f64 * 2.88, 0., 0.], None);
    }
    for (charge, model, state, show_notice) in [
        (0, MlipModel::OrbV3Omat, "1027 e⁻ · Doublet (2)", true),
        (1, MlipModel::OrbV3Omat, "1026 e⁻ · Singlet (1)", false),
        (0, MlipModel::OrbMolV2Fp32, "1027 e⁻ · Doublet (2)", false),
    ] {
        gold.atoms[0].charge = charge;
        let mut studio = Studio::new(None, gold.clone(), None, None, [1; 3]);
        studio.compute.family = BackendFamily::Mlip;
        studio.compute.task = ComputeTask::SinglePoint;
        studio.compute.mlip_model = model;
        let mut ui = UserInterface::build(
            compute_page(&studio, settings),
            Size::new(320., 900.),
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let contains = |s: &str| labels.0.iter().any(|(text, _)| text.contains(s));
        assert!(contains(&format!("Charge {charge} · {state}")));
        assert_eq!(contains("spin-independent"), show_notice);
        if charge != 0 {
            assert!(contains("OMat requires a neutral structure"));
        }
    }
}

#[tokio::test]
async fn studio_hud_controls_fit_and_respond_after_resizing_the_inspector() {
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");

    let mut molecule = Studio::new(
        None,
        Structure::preset(Preset::Caffeine),
        None,
        None,
        [1; 3],
    );
    molecule.tool = Tool::Fragment;
    molecule.build_palette = BuildPalette::FunctionalGroup;
    molecule.fragment_category = FragmentCategory::Ligands;
    molecule.active_fragment = FragmentKind::Bipy;
    let mut crystal = Structure::preset(Preset::CsPbI3Perovskite);
    crystal.store_periodic_bonds();
    crystal.space_group = Some("LongImportedSpaceGroup".repeat(6));
    crystal.atoms[0].frozen = true;
    let mut periodic = Studio::new(None, crystal, None, None, [2, 2, 3]);
    periodic.label_mode = LabelMode::Heteroatoms;
    periodic.look = Look::Glossy;

    for studio in [&molecule, &periodic] {
        let mut ui = UserInterface::build(
            viewport_controls(studio),
            studio.viewport_size,
            Cache::new(),
            &mut renderer,
        );
        // Relayout the same widgets before Studio receives the sensor update.
        for (window, inspector) in [
            (1024., 360.),
            (1280., 360.),
            (1280., 640.),
            (1280., 0.),
            (1188., 360.),
            (1187., 360.),
        ] {
            let size = Size::new(window - 68. - inspector, 480.);
            ui = ui.relayout(size, &mut renderer);
            let mut labels = HudText::default();
            ui.operate(&renderer, &mut labels);
            for (label, bounds) in &labels.0 {
                assert!(
                    bounds.width > 0. && bounds.is_within(&Rectangle::with_size(size)),
                    "{label} at {bounds:?} outside {size:?}"
                );
            }
            let bounds = |label: &str| {
                labels
                    .0
                    .iter()
                    .find(|(name, _)| name == label)
                    .unwrap_or_else(|| panic!("missing {label} at {size:?}"))
                    .1
            };
            let formula = bounds(&studio.analysis().formula);
            let style = bounds("Ball & stick");
            // Include button and card padding around the measured text.
            let area = super::super::viewport::fit_area(size);
            assert!(
                style.y + style.height + 8. <= area.y,
                "{style:?} at {size:?}"
            );
            if studio.structure.cell.is_some() {
                let metadata = labels
                    .0
                    .iter()
                    .find(|(label, _)| label.ends_with('…'))
                    .expect("long space group is shortened");
                for rect in [
                    formula,
                    metadata.1,
                    bounds("Rotate"),
                    bounds("1 frozen"),
                    bounds("Labels: Hetero"),
                ] {
                    assert!(rect.y + rect.height + 8. <= area.y, "{rect:?} at {size:?}");
                }
            }
            assert!(area.y + area.height <= bounds("Fit").y - 8.);
            if inspector == 0. {
                assert!((style.center_y() - formula.center_y()).abs() < 12.);
            } else if window == 1024. {
                assert!(style.y > formula.y + formula.height);
            }
            let mut click = |label: &str| {
                let mut actions = Vec::new();
                let _ = ui.update(
                    &[
                        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    ],
                    mouse::Cursor::Available(bounds(label).center()),
                    &mut renderer,
                    &mut clipboard::Null,
                    &mut actions,
                );
                actions
                    .pop()
                    .unwrap_or_else(|| panic!("unreachable {label} at {size:?}"))
            };
            for style in RenderStyle::ALL {
                assert!(matches!(click(style.label()), Action::SetRenderStyle(s) if s == style));
            }
            let label = format!("Labels: {}", studio.label_mode.label());
            assert!(matches!(click(&label), Action::CycleLabelMode));
            if studio.structure.cell.is_some() {
                assert!(matches!(click("Glossy"), Action::ToggleLook));
                assert!(matches!(click("Poly"), Action::TogglePolyhedra));
                assert!(matches!(
                    click("a*"),
                    Action::LookAlong(ViewDirection::AStar)
                ));
            } else {
                assert!(matches!(click("H"), Action::ToggleHydrogens));
                assert!(matches!(click("Flat"), Action::ToggleLook));
            }
            assert!(matches!(
                click("Iso"),
                Action::LookAlong(ViewDirection::Iso)
            ));
            let projection = if studio.camera.is_ortho() {
                "Ortho"
            } else {
                "Persp"
            };
            assert!(matches!(click(projection), Action::TogglePerspective));
            assert!(matches!(click("Fit"), Action::FitCamera));
        }
    }
}

#[tokio::test]
async fn periodic_table_reaches_every_element_with_the_inspector_open() {
    use crate::app::studio3d::{StudioDocument, ViewportEvent, handle_studio_local_action};
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();

    let mut studio = Studio::new(None, Structure::empty(), None, None, [1; 3]);
    handle_studio_local_action(
        &mut studio,
        Action::SetPeriodicPicker(Some("studio3d-periodic-table")),
    );
    let mut ui = UserInterface::build(
        viewport_area(&studio, None, CanvasTheme::Light, ColorTheme::Publication),
        studio.viewport_size,
        Cache::new(),
        &mut renderer,
    );
    for size in [
        Size::new(596., 480.),
        Size::new(522., 480.),
        Size::new(950., 680.),
    ] {
        ui = ui.relayout(size, &mut renderer);
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let mut click = |pos| {
            let mut actions = Vec::new();
            let _ = ui.update(
                &[
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                ],
                mouse::Cursor::Available(pos),
                &mut renderer,
                &mut clipboard::Null,
                &mut actions,
            );
            assert_eq!(actions.len(), 1, "{pos:?} {actions:?}");
            actions.pop().unwrap()
        };
        for (z, el) in reshiki::chemistry::ELEMENTS.iter().enumerate().skip(1) {
            assert_ne!(element_name(el.symbol), el.symbol);
            // H also labels the independent hydrogen visibility control.
            let pair = labels
                .0
                .windows(2)
                .find(|pair| pair[1].0 == el.symbol && pair[0].0 == z.to_string())
                .unwrap_or_else(|| panic!("missing {} at {size:?}", el.symbol));
            for (_, bounds) in pair {
                assert!(bounds.width > 0. && bounds.is_within(&Rectangle::with_size(size)));
            }
            let bounds = pair[1].1;
            let action = click(bounds.center());
            assert!(
                matches!(&action, Action::PickPeriodicElement(_, symbol) if symbol==el.symbol),
                "{action:?}"
            );
            if size.width == 596. {
                let mut target = Studio::new(None, Structure::empty(), None, None, [1; 3]);
                handle_studio_local_action(
                    &mut target,
                    Action::SetPeriodicPicker(Some("studio3d-periodic-table")),
                );
                handle_studio_local_action(&mut target, action);
                assert!(target.periodic_picker_opener.is_none());
                assert_eq!(target.tool, Tool::Atom);
                handle_studio_local_action(
                    &mut target,
                    Action::Viewport(ViewportEvent::ClickEmpty {
                        world: [0.; 3],
                        snap_anchor: None,
                        additive: false,
                    }),
                );
                let saved = StudioDocument::from_studio(&target)
                    .to_json_pretty()
                    .unwrap();
                let reopened = StudioDocument::from_json(&saved).unwrap();
                assert_eq!(reopened.structure.atoms[0].element, el.symbol);
                handle_studio_local_action(&mut target, Action::Undo);
                assert!(target.structure.atoms.is_empty());
            }
        }
        assert!(matches!(
            click(iced::Point::new(4., 4.)),
            Action::SetPeriodicPicker(None)
        ));
    }
}

#[test]
fn escape_dismisses_the_table_without_losing_the_selected_site() {
    use crate::app::{App, Message};
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let _ = app.studio3d_action(Action::LoadPreset(Preset::Ferrocene));
    let _ = app.studio3d_action(Action::SelectAtomFromList(0));
    let _ = app.studio3d_action(Action::SetPeriodicPicker(Some("studio3d-periodic-table")));
    let _ = app.update(Message::Escape);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.periodic_picker_opener.is_none());
    assert_eq!(studio.selection, [0]);
}

#[tokio::test]
async fn steric_controls_show_the_ligand_center_and_keep_both_axis_commands_reachable() {
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut m = Structure::empty();
    let pd = m.add_atom("Pd", [0.; 3], None);
    let n = m.add_atom("N", [2., 0., 0.], Some(pd));
    let c = m.add_atom("C", [3., 1., 0.], Some(n));
    let mut studio = Studio::new(None, m, None, None, [1; 3]);
    studio
        .collapsed_sections
        .remove("Molecular & Steric Descriptors");
    studio.sterimol_axis = Some((pd, n));
    studio.selection = vec![c, n];
    let size = Size::new(306., 2400.);
    let mut ui = UserInterface::build(
        analyze::analyze_page(&studio),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut labels = HudText::default();
    ui.operate(&renderer, &mut labels);
    let bounds = |label: &str| {
        let rect = labels
            .0
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label}"))
            .1;
        assert!(
            rect.width > 0. && rect.is_within(&Rectangle::with_size(size)),
            "{label} {rect:?}"
        );
        rect
    };
    let hint = bounds(&format!(
        "Use selection will center on {}.",
        studio.atom_label(pd)
    ));
    assert!(hint.y > bounds("Use selection").y);
    let pin = bounds("Pin selected pair");
    assert!(pin.x + pin.width < bounds("Unpin axis").x);
    let mut click = |label: &str| {
        let mut actions = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(bounds(label).center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        actions
    };
    assert!(matches!(&*click("Unpin axis"), [Action::UnpinSterimolAxis]));
    assert!(matches!(
        &*click("Pin selected pair"),
        [Action::SetSterimolFromSelection]
    ));
    assert!(matches!(
        &*click("Use selection"),
        [Action::UseBuriedSelection]
    ));
}

#[tokio::test]
async fn tolman_mode_controls_fit_and_select_the_other_mode_in_a_narrow_inspector() {
    use crate::app::studio3d::{handle_studio_local_action, tolman::tests::twisted_methyls};
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut studio = Studio::new(None, twisted_methyls(60.), None, None, [1; 3]);
    studio.page = InspectorPage::Analyze;
    let size = Size::new(306., 2400.);
    let mut following_section = None;
    for (label, mode, angle) in [
        ("Minimum cone", TolmanMode::Minimum, "133.8°"),
        ("Current geometry", TolmanMode::Current, "118.8°"),
    ] {
        let mut ui = UserInterface::build(
            analyze::analyze_page(&studio),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let rect = |name: &str| {
            let r = labels
                .0
                .iter()
                .find(|(s, _)| s == name)
                .unwrap_or_else(|| panic!("missing {name}"))
                .1;
            assert!(
                r.width > 0. && r.is_within(&Rectangle::with_size(size)),
                "{name}: {r:?}"
            );
            r
        };
        assert!(
            rect("Current geometry").x + rect("Current geometry").width < rect("Minimum cone").x
        );
        assert!(rect(angle).y > rect("Standard 2.28 Å").y);
        let next = rect("Structure Overlay & RMSD").y;
        if let Some(previous) = following_section.replace(next) {
            assert_eq!(
                next, previous,
                "mode change shifted the scrollable inspector"
            );
        }
        let mut actions = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(rect(label).center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        drop(ui);
        assert!(matches!(&*actions,[Action::SetTolmanMode(m)] if *m==mode));
        handle_studio_local_action(&mut studio, actions.pop().unwrap());
    }
    assert_eq!(studio.tolman_mode, TolmanMode::Current);
}

#[tokio::test]
async fn long_reference_names_leave_clear_reachable_and_comparisons_explain_save_scope() {
    use super::super::compute::ComputeTask;
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let size = Size::new(306., 2400.);
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    studio
        .load_reference_overlay(
            "ethanol_conformer_00015_optimized_with_frozen_bond_scan_reference_geometry.xyz".into(),
            studio.structure.clone(),
        )
        .unwrap();
    studio
        .collapsed_sections
        .insert("Molecular & Steric Descriptors");
    studio.compute.task = ComputeTask::Neb;
    let mlip = ModelControls::default();
    let mut ui = UserInterface::build(
        analyze::analyze_page(&studio),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut labels = HudText::default();
    ui.operate(&renderer, &mut labels);
    let clear = labels.0.iter().find(|(s, _)| s == "Clear").unwrap().1;
    let name = labels
        .0
        .iter()
        .find(|(s, _)| s.ends_with("_geometry.xyz"))
        .unwrap()
        .1;
    assert!(
        name.height > clear.height && name.x + name.width < clear.x,
        "{name:?}, {clear:?}"
    );
    assert!(
        clear.width >= 20. && clear.is_within(&Rectangle::with_size(size)),
        "{clear:?}"
    );
    let mut actions = Vec::new();
    let _ = ui.update(
        &[
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
        mouse::Cursor::Available(clear.center()),
        &mut renderer,
        &mut clipboard::Null,
        &mut actions,
    );
    assert!(matches!(&*actions, [Action::ClearReferenceOverlay]));
    assert!(
        labels
            .0
            .iter()
            .any(|(label, _)| label.contains("Save excludes this reference"))
    );
    let mut ui = UserInterface::build(
        compute::compute_page(&studio, mlip),
        size,
        Cache::new(),
        &mut renderer,
    );
    let mut labels = HudText::default();
    ui.operate(&renderer, &mut labels);
    assert!(
        labels
            .0
            .iter()
            .any(|(label, _)| label.contains("Save excludes both endpoints"))
    );
}

#[tokio::test]
async fn reversed_coordinate_picks_show_unfreeze() {
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    for (i, kind) in ["bond", "angle", "dihedral"].iter().enumerate() {
        let atoms = &[0, 1, 2, 8][..i + 2];
        assert!(studio.structure.toggle_internal_freeze(atoms));
        studio.selection = atoms.iter().rev().copied().collect();
        let mut ui = UserInterface::build(
            build_page(&studio, None, Space::new().into()),
            Size::new(340., 2400.),
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let expected = format!("Unfreeze {kind}");
        assert!(
            labels.0.iter().any(|(label, _)| label == &expected),
            "{expected}"
        );
    }
}

#[tokio::test]
async fn coordinate_slider_finishes_keyboard_and_wheel_edits_only_on_change() {
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let slider: Element<'_, Action> = iced::widget::slider(1_f32..=4., 2., Action::SlideBondLength)
        .on_release(Action::EndSliderDrag)
        .into();
    let mut ui = UserInterface::build(slider, Size::new(240., 22.), Cache::new(), &mut renderer);
    let press = |repeat| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::ArrowUp),
            modified_key: Key::Named(Named::ArrowUp),
            physical_key: Physical::Code(Code::ArrowUp),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat,
        })
    };
    let release = Event::Keyboard(keyboard::Event::KeyReleased {
        key: Key::Named(Named::ArrowUp),
        modified_key: Key::Named(Named::ArrowUp),
        physical_key: Physical::Code(Code::ArrowUp),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
    });
    let wheel = |x, y| {
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x, y },
        })
    };
    let mut send = |events: &[Event]| {
        let mut actions = Vec::new();
        let _ = ui.update(
            events,
            mouse::Cursor::Available(iced::Point::new(60., 6.)),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        actions
    };
    assert!(matches!(
        send(&[press(false), press(true), release.clone()]).as_slice(),
        [
            Action::SlideBondLength(3.),
            Action::SlideBondLength(4.),
            Action::EndSliderDrag
        ]
    ));
    assert!(send(&[press(false), release]).is_empty());
    assert!(
        send(&[
            Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL)),
            wheel(0., 1.)
        ])
        .is_empty()
    );
    assert!(matches!(
        send(&[wheel(0., -1.)]).as_slice(),
        [Action::SlideBondLength(3.), Action::EndSliderDrag]
    ));
    assert!(send(&[wheel(1., 0.)]).is_empty());
}

#[tokio::test]
async fn studio_measurement_accepts_numbered_keyboard_picks_across_atom_pages() {
    use crate::app::studio3d::handle_studio_local_action;
    use iced::advanced::widget::operation;
    use iced::keyboard::{
        self, Key,
        key::{Code, Named, Physical},
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .unwrap();
    let mut structure = Structure::preset(Preset::Ethanol);
    let carbon = structure.atoms[0].clone();
    for n in structure.atoms.len()..101 {
        let mut atom = carbon.clone();
        atom.xyz = [n as f64 * 3., 0., 0.];
        structure.atoms.push(atom);
    }
    let mut studio = Studio::new(None, structure, None, None, [1; 3]);
    let size = Size::new(1280., 800.);
    let mlip = ModelControls::default();
    handle_studio_local_action(&mut studio, Action::SetTool(Tool::Measure));
    handle_studio_local_action(&mut studio, Action::SetAtomTablePage(Some(1)));
    let mut cache = Cache::new();
    for (number, expected) in [
        ("0", None),
        ("102", None),
        ("1", Some(0)),
        ("101", Some(100)),
    ] {
        handle_studio_local_action(&mut studio, Action::SetMeasurementAtom(number.into()));
        let mut ui = UserInterface::build(
            view(
                &studio,
                CanvasTheme::Light,
                ColorTheme::default(),
                360.,
                false,
                None,
                mlip,
                None,
                None,
                &[],
                Vec::new(),
            ),
            size,
            cache,
            &mut renderer,
        );
        let mut focus: Box<dyn Operation> =
            Box::new(accessibility::FocusControl::new("studio3d-measure-number"));
        loop {
            ui.operate(&renderer, focus.as_mut());
            match focus.finish() {
                operation::Outcome::Chain(next) => focus = next,
                _ => break,
            }
        }
        let mut collect = accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        assert!(
            snapshot.duplicate_ids.is_empty(),
            "{:?}",
            snapshot.duplicate_ids
        );
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|n| n.id == "studio3d-measure-number" && n.focused)
        );
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|n| n.id == "studio3d-measure-pick" && n.enabled == expected.is_some())
        );
        let rows = snapshot
            .nodes
            .iter()
            .filter(|n| n.id.starts_with("studio3d-atom-"))
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(rows, ["studio3d-atom-100"]);
        let mut actions = vec![];
        let _ = ui.update(
            &[Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Enter),
                modified_key: Key::Named(Named::Enter),
                physical_key: Physical::Code(Code::Enter),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            })],
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        cache = ui.into_cache();
        let picked = actions.into_iter().find_map(|action| match action {
            Action::SelectAtomFromList(index) => Some(index),
            _ => None,
        });
        assert_eq!(picked, expected);
        if let Some(index) = picked {
            handle_studio_local_action(&mut studio, Action::SelectAtomFromList(index));
            assert!(studio.measurement_atom.is_empty());
        }
    }
    assert_eq!(studio.selection, [0, 100]);
}

#[tokio::test]
async fn compute_panel_shows_legacy_and_unavailable_saved_method_notices_and_disables_run() {
    use crate::app::studio3d::compute::{
        BackendFamily, ComputeTask, ForceFieldKind, MlipModel, SavedComputeMethod,
    };
    use crate::app::studio3d::handle_studio_local_action;

    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mlip = ModelControls::default();
    let size = Size::new(320., 1100.);

    // 1. Legacy document notice appears until the user explicitly chooses a Compute method.
    let mut legacy = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    legacy.compute.legacy_method_unset = true;
    {
        let mut ui = UserInterface::build(
            compute_page(&legacy, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        assert!(
            labels
                .0
                .iter()
                .any(|(s, _)| s.contains("This older file did not save a Compute method")),
            "{:?}",
            labels.0
        );
    }
    handle_studio_local_action(&mut legacy, Action::SetMlipModel(MlipModel::LocalDemo));
    {
        let mut ui = UserInterface::build(
            compute_page(&legacy, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        assert!(
            !labels
                .0
                .iter()
                .any(|(s, _)| s.contains("This older file did not save a Compute method"))
        );
    }

    // 2. Unknown saved method keeps Run disabled, states the reason, and allows choosing a family.
    let mut unknown = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
    unknown
        .compute
        .apply_saved_method(SavedComputeMethod::Unknown("future-xtb".into()), false);
    unknown.compute.task = ComputeTask::SinglePoint;
    {
        let mut ui = UserInterface::build(
            compute_page(&unknown, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        assert!(labels.0.iter().any(|(s, _)| s.contains("future-xtb")));
        assert!(
            labels
                .0
                .iter()
                .any(|(s, _)| s.contains("Saved method is unavailable"))
        );
        let run_bounds = labels
            .0
            .iter()
            .find(|(s, _)| s.starts_with("Run future-xtb"))
            .expect("disabled run button")
            .1;
        let mut actions = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(run_bounds.center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        assert!(actions.is_empty(), "unavailable method must not run");

        let mlip_bounds = labels
            .0
            .iter()
            .find(|(s, _)| s == "ML Potential")
            .expect("ML Potential family tab")
            .1;
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(mlip_bounds.center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        assert!(matches!(
            &*actions,
            [Action::SetBackendFamily(BackendFamily::Mlip)]
        ));
    }

    // 3. Known built-in method incompatible with the structure keeps Run disabled and shows reason.
    let mut periodic_ff = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
    periodic_ff.compute.apply_saved_method(
        SavedComputeMethod::ForceField(ForceFieldKind::Mmff94s),
        true,
    );
    periodic_ff.compute.task = ComputeTask::SinglePoint;
    {
        let mut ui = UserInterface::build(
            compute_page(&periodic_ff, mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        assert!(
            labels
                .0
                .iter()
                .any(|(s, _)| s.contains("does not support periodic boundary conditions")),
            "{:?}",
            labels.0
        );
        let run_bounds = labels
            .0
            .iter()
            .find(|(s, _)| s.starts_with("Run MMFF94s"))
            .expect("disabled MMFF94s run button")
            .1;
        let mut actions = Vec::new();
        let _ = ui.update(
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(run_bounds.center()),
            &mut renderer,
            &mut clipboard::Null,
            &mut actions,
        );
        assert!(actions.is_empty());
    }
}
