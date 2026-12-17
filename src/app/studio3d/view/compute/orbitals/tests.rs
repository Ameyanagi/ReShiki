use super::*;
use crate::app::xtb::orbitals::ISO;
use reshiki::qcdata::Spin;

fn levels_for(label: &str, occupied: usize, count: usize) -> Column {
    Column {
        spin: Spin::Alpha,
        label: label.into(),
        energies_ev: (0..count)
            .map(|i| (i as f64 - occupied as f64) * 0.5)
            .collect(),
        occupations: (0..count)
            .map(|i| if i < occupied { 1. } else { 0. })
            .collect(),
        occupied: Some(occupied),
    }
}

#[test]
fn changing_spin_tracks_occupied_and_virtual_offsets() {
    let alpha = levels_for("α", 4, 10);
    let beta = levels_for("β", 3, 10);
    for (from, to) in [(0, 0), (2, 1), (3, 2), (4, 3), (5, 4), (9, 8)] {
        assert_eq!(corresponding_level(&alpha, from, &beta), Some(to));
    }
    assert_eq!(corresponding_level(&beta, 9, &alpha), Some(9));
    let empty = levels_for("β", 0, 1);
    assert_eq!(corresponding_level(&alpha, 3, &empty), Some(0));
    let studio = Studio::new(
        None,
        crate::app::studio3d::Structure::empty(),
        None,
        None,
        [1; 3],
    );
    let _ = levels(&studio, &[empty], Some((0, 0)), ISO, true);
}

#[test]
fn orbital_target_numbers_neb_images_from_one_and_trajectory_frames_from_zero() {
    use crate::app::studio3d::{
        Preset, Structure,
        compute::{self, ComputeConfig, TrajectoryFrame},
    };

    assert_eq!(target_label(None), "Working geometry");
    let mut result = compute::run_local_calculation(
        &Structure::preset(Preset::Ethanol),
        &ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        },
    );
    assert_eq!(target_label(Some(&result)), "Result geometry");
    result.frames.resize(9, TrajectoryFrame::default());
    for (index, image, frame) in [
        (0, "Image 1 of 9", "Frame 0 / 8"),
        (4, "Image 5 of 9", "Frame 4 / 8"),
        (8, "Image 9 of 9", "Frame 8 / 8"),
    ] {
        result.active_frame = index;
        result.task = ComputeTask::Neb;
        assert_eq!(target_label(Some(&result)), image);
        result.task = ComputeTask::GeometryOpt;
        assert_eq!(target_label(Some(&result)), frame);
    }
}

#[test]
fn orbital_panel_uses_cached_input_and_follows_charge_edits() {
    use crate::app::studio3d::{InspectorPage, Preset, Structure, handle_studio_local_action};
    let mut studio = Studio::new(None, Structure::preset(Preset::Benzene), None, None, [1; 3]);
    studio.page = InspectorPage::Compute;
    let input = |studio: &Studio| {
        let input = studio.engine_input();
        (input.charge, input.electrons)
    };
    assert_eq!(input(&studio), (0, 42));
    let _ = panel(&studio);
    studio.selection = vec![0];
    handle_studio_local_action(&mut studio, Action::SetAtomCharge(1));
    assert_eq!(input(&studio), (1, 41));
    handle_studio_local_action(&mut studio, Action::Undo);
    assert_eq!(input(&studio), (0, 42));
}

#[tokio::test]
#[ignore = "Opt-in compact Studio orbital control layout and native activation"]
async fn native_orbital_controls_have_bounded_width_and_keyboard_actions() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::{Rectangle, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Activate, Collect};

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("headless renderer");
    let size = Size::new(226., 200.);
    let studio = Studio::new(
        None,
        crate::app::studio3d::Structure::empty(),
        None,
        None,
        [1; 3],
    );
    let columns = [levels_for("α", 1024, 2048), levels_for("β", 1023, 2048)];
    let scoped_action = |press: &Activate<Action>| {
        let Some(Action::CellInput(scope, input)) = press.message() else {
            panic!("expected a scoped compute action");
        };
        assert_eq!(*scope, studio.viewport_scope());
        input.as_ref().clone()
    };
    for enabled in [false, true] {
        let mut ui = UserInterface::build(
            levels(&studio, &columns, Some((0, 1023)), ISO, enabled),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut collect = Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let tree = collect.snapshot();
        assert!(tree.duplicate_ids.is_empty());
        assert_eq!(tree.nodes.len(), 8 + PRESETS.len());
        for n in &tree.nodes {
            assert!(
                n.bounds.x >= -0.5 && n.bounds.x + n.bounds.width <= size.width + 0.5,
                "{n:?}"
            );
            assert!(n.visible_bounds.is_some());
            assert_eq!(n.enabled, enabled);
        }
        for (i, preset) in PRESETS.into_iter().enumerate() {
            let id = format!("studio3d-orbital-iso-{i}");
            let node = tree.nodes.iter().find(|n| n.id == id).unwrap();
            assert_eq!(node.checked, Some(preset == ISO));
            assert!(node.name.contains(&format!("{preset:.2}")));
            let mut press = Activate::<Action>::new(id);
            ui.operate(&renderer, &mut operation::black_box(&mut press));
            if enabled {
                assert!(matches!(scoped_action(&press), Action::SetOrbitalIsovalue(n) if n == i));
            } else {
                assert!(press.message().is_none());
            }
        }
        for (id, expected) in [
            ("spin-1", (1, 1022)),
            ("LUMO", (0, 1024)),
            ("jump-back", (0, 923)),
            ("next", (0, 1024)),
        ] {
            let mut press = Activate::<Action>::new(format!("studio3d-orbital-{id}"));
            ui.operate(&renderer, &mut operation::black_box(&mut press));
            if enabled {
                assert!(
                    matches!(scoped_action(&press), Action::SelectOrbital(c,n) if (c,n)==expected)
                );
            } else {
                assert!(press.message().is_none());
            }
        }
    }
}
