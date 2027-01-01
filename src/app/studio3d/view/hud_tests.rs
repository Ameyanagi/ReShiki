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
            viewport_area(studio, CanvasTheme::Light, ColorTheme::default()),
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
    let mlip = MlipState::default();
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
                None,
                &mlip,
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
