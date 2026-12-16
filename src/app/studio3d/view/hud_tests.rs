use super::*;
use crate::app::studio3d::{BuildPalette, FragmentCategory, FragmentKind, LabelMode, Structure};
use iced::advanced::{
    clipboard, mouse,
    renderer::Headless,
    widget::{Id, Operation},
};
use iced::{Event, Rectangle, Size};
use iced_runtime::{UserInterface, user_interface::Cache};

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
    let mlip = MlipState::default();
    for preset in [Preset::Ethanol, Preset::Pt111Slab] {
        let mut studio = Studio::new(None, Structure::preset(preset), None, None, [1; 3]);
        // A net charge rules out OMat even when the checkpoint is installed.
        studio.structure.atoms[0].charge = 1;
        // Even on machines with a worker installed, a missing custom command is unavailable.
        studio
            .compute
            .set_mlip_model_for(MlipModel::UmaS1p1, studio.structure.cell.is_some());
        studio.compute.worker_cmd.clear();
        studio.mlip_models_open = true;
        let size = Size::new(306., 1100.);
        let mut ui = UserInterface::build(
            compute::mlip_picker(&studio, &mlip),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        let mut click = |label: &str| {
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
                &mut renderer,
                &mut clipboard::Null,
                &mut actions,
            );
            actions
        };
        assert!(click("Neutral only").is_empty());
        assert!(click("Orb-v3 OMat").is_empty());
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

#[derive(Default)]
struct HudText(Vec<(String, Rectangle)>);

impl Operation for HudText {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        visit(self);
    }

    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, label: &str) {
        self.0.push((label.to_owned(), bounds));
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
    let settings = MlipState::default();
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
            compute_page(&studio, &settings),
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
        for (window, inspector) in [(1024., 360.), (1280., 360.), (1280., 640.), (1280., 0.)] {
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
