use super::*;
use crate::app::studio3d::{BuildPalette, FragmentCategory, FragmentKind, LabelMode, Structure};
use iced::advanced::{
    clipboard, mouse,
    renderer::Headless,
    widget::{Id, Operation},
};
use iced::{Event, Rectangle, Size};
use iced_runtime::{UserInterface, user_interface::Cache};

#[derive(Default)]
struct HudText(Vec<(String, Rectangle)>);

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
    let mlip = MlipState::default();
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
                context_bar(&studio, false),
                container(compute_page(&studio, &mlip)).width(360)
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
