//! The actual bottom dock, including chrome, at the minimum window size.
use super::*;
use crate::app::xtb::{Action, Failure, RunEvent, View, palette};
use iced::advanced::widget::{Id, Operation, operation::Scrollable};

#[derive(Default, Debug)]
struct Bounds {
    status: Option<Rectangle>,
    dock: Option<Rectangle>,
    body: Option<Rectangle>,
    body_content: Option<Rectangle>,
    failure_body: Option<(Rectangle, Rectangle)>,
    recovery_actions: Vec<(String, Rectangle)>,
}

impl Operation for Bounds {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&Id::from("xtb-results-bottom")) {
            self.dock = Some(bounds);
        } else if id == Some(&Id::from("status-bar")) {
            self.status = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::from("xtb-results-body")) {
            self.body = Some(bounds);
            self.body_content = Some(content);
        } else if id == Some(&Id::from("xtb-failure-body")) {
            self.failure_body = Some((bounds, content));
        }
    }

    fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
        if matches!(text, "Retry at 1000 K" | "Run again" | "Copy details") {
            self.recovery_actions.push((text.to_owned(), bounds));
        }
    }
}

fn measure(app: &App, renderer: &iced::Renderer, size: Size) -> Bounds {
    measure_element(app.view(), renderer, size)
}

fn measure_element(
    mut view: Element<'_, Message>,
    renderer: &iced::Renderer,
    size: Size,
) -> Bounds {
    let mut tree = Tree::new(view.as_widget());
    let node =
        view.as_widget_mut()
            .layout(&mut tree, renderer, &layout::Limits::new(Size::ZERO, size));
    let mut bounds = Bounds::default();
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), renderer, &mut bounds);
    bounds
}

fn act(app: &mut App, action: palette::Action) {
    let _ = app.update(Message::Xtb(Action::Palette(action)));
}

fn window(app: &mut App, size: Size) {
    app.xtb.dock.inspector = false;
    let event = iced::window::Event::Opened {
        position: None,
        size,
    };
    let _ = app.update(crate::app::window_size_event(&event).expect("logical window size message"));
}

fn fixture(app: &mut App, renderer: &iced::Renderer, size: Size) {
    window(app, size);
    features::xtb_results(app, &features::Driver::new(renderer));
    // Add levels and a light vibration spectrum so the same real palette
    // fixture exercises every body-height choice without starting a worker.
    let mut result = (*app.tab.doc.science.results[0].result).clone();
    result.orbitals = Some(
        serde_json::from_value(serde_json::json!({
            "core_electrons": [2, 0, 0, 0, 0],
            "alpha": {
                "energies_hartree": [-0.7, -0.5, -0.4, -0.3, 0.2, 0.4],
                "occupations": [2., 2., 2., 2., 0., 0.]
            },
            "beta": "restricted"
        }))
        .unwrap(),
    );
    result.vibrations = Some(
        serde_json::from_value(serde_json::json!({
            "frequencies_cm1": [650., 1400., 2900.],
            "ir_intensities_km_mol": [50., 120., 80.]
        }))
        .unwrap(),
    );
    // The omitted-data note exercises variable footer chrome as well.
    result.omitted_bytes = Some(2048);
    let result = std::sync::Arc::new(result);
    app.tab.doc.science.results[0].result = result.clone();
    app.xtb_show_result(&result);
}

#[tokio::test]
#[ignore = "Opt-in renderer bounds and snapshots; optional RESHIKI_XTB_PALETTE_QA_DIR"]
async fn bottom_results_palette_keeps_its_window_budget() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let output = std::env::var_os("RESHIKI_XTB_PALETTE_QA_DIR").map(std::path::PathBuf::from);
    if let Some(output) = &output {
        std::fs::create_dir_all(output).unwrap();
    }
    for (name, mode) in [
        ("light", crate::appearance::Mode::Light),
        ("dark", crate::appearance::Mode::Dark),
    ] {
        for size in [Size::new(1040., 712.), Size::new(1440., 900.)] {
            let (mut app, _) = App::new();
            app.appearance.mode = mode;
            fixture(&mut app, &renderer, size);
            assert_eq!(app.tab.xtb.palette.collapsed, size.height < 800.);
            if app.tab.xtb.palette.collapsed {
                let bounds = measure(&app, &renderer, size);
                assert!(bounds.body.is_none(), "collapsed: {bounds:?}");
                act(&mut app, palette::Action::Collapse);
            }
            for stale in [false, true] {
                if stale {
                    let before = app.tab.doc.clone();
                    let carbon = app.tab.doc.atoms[0].id;
                    let added = app.tab.doc.add_atom("C", World::new(0., 40.));
                    app.tab.doc.add_bond(carbon, added, 1, "plain");
                    app.changed(before);
                }
                for view in [
                    View::Summary,
                    View::Steps,
                    View::Vibrations,
                    View::Orbitals,
                    View::Log,
                ] {
                    act(&mut app, palette::Action::View(view));
                    let bounds = measure(&app, &renderer, size);
                    let dock = bounds.dock.expect("bottom palette");
                    let body = bounds.body.expect("expanded body");
                    // Vibrations' pinned transport takes the Path budget.
                    let budget = if view == View::Vibrations {
                        palette::path_dock_height(size.height)
                    } else {
                        palette::dock_height(size.height)
                    };
                    assert!(
                        (dock.height - budget).abs() < 0.1,
                        "{name} {size:?} {view:?} stale {stale}: {bounds:?}"
                    );
                    let status = bounds.status.expect("window status bar");
                    assert!((dock.y + dock.height - status.y).abs() < 1.);
                    assert!((status.y + status.height - size.height).abs() < 1.);
                    assert!(body.height >= 60.);
                    if let Some(output) = &output
                        && !stale
                        && matches!(view, View::Steps | View::Vibrations)
                    {
                        snapshot(
                            &mut app,
                            &mut renderer,
                            size,
                            &output.join(format!(
                                "{name}-{}-{}.png",
                                size.width,
                                view.name().to_lowercase(),
                            )),
                        );
                    }
                    eprintln!("{name} {size:?} {view:?} stale {stale}: {bounds:?}");
                }
            }
            for (failure, actions) in [
                (
                    Failure::Scf("SCF iteration limit reached. ".repeat(160)),
                    &["Retry at 1000 K"][..],
                ),
                (
                    Failure::crashed("Worker exited"),
                    &["Run again", "Copy details"][..],
                ),
            ] {
                let (mut app, _) = App::new();
                app.appearance.mode = mode;
                window(&mut app, size);
                features::xtb_halocarbon(&mut app);
                app.tab.xtb.palette.collapsed = true;
                app.xtb_answer(RunEvent::Done(Err(failure)));
                let bounds = measure_element(
                    app.xtb_bottom_palette().expect("failure palette"),
                    &renderer,
                    size,
                );
                let dock = bounds.dock.expect("bottom dock");
                let (body, content) = bounds.failure_body.expect("expanded failure details");
                assert!(dock.height <= size.height * 0.4 + 0.1);
                assert!(body.is_within(&dock));
                if actions.len() == 1 {
                    assert!(content.height > body.height, "long SCF details scroll");
                }
                assert_eq!(bounds.recovery_actions.len(), actions.len());
                for ((action, rect), expected) in bounds.recovery_actions.iter().zip(actions) {
                    assert_eq!(action, expected);
                    assert!(rect.is_within(&body), "{action}: {bounds:?}");
                }
            }
        }
    }
}

/// At the default window, the docked UV-Vis tab shows its whole chart,
/// x-axis labels included, without scrolling the results body.
#[tokio::test]
#[ignore = "Opt-in renderer bounds; RESHIKI_PERF_RENDERER selects the backend"]
async fn docked_uv_vis_fits_without_scrolling() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let size = Size::new(1440., 900.);
    let (mut app, _) = App::new();
    fixture(&mut app, &renderer, size);
    let mut result = (*app.tab.doc.science.results[0].result).clone();
    result.excited_states = serde_json::from_value(serde_json::json!([
        {"index": 1, "multiplicity": 1, "energy_ev": 3.5, "oscillator_strength": 0.0002},
        {"index": 2, "multiplicity": 1, "energy_ev": 6.1, "oscillator_strength": 0.4,
         "configurations": [{"from": {"index": 3}, "to": {"index": 4},
                             "direction": "excitation", "weight": 0.92}]}
    ]))
    .unwrap();
    let result = std::sync::Arc::new(result);
    app.tab.doc.science.results[0].result = result.clone();
    app.xtb_show_result(&result);
    act(&mut app, palette::Action::View(View::UvVis));
    let _ = app.update(Message::Xtb(Action::UvVis(
        crate::app::xtb::uv_vis::Action::Select(1),
    )));
    let bounds = measure(&app, &renderer, size);
    let (body, content) = (bounds.body.unwrap(), bounds.body_content.unwrap());
    assert!(
        content.height <= body.height + 0.5,
        "the UV-Vis body scrolls: {content:?} in {body:?}"
    );
    if let Some(output) = std::env::var_os("RESHIKI_XTB_PALETTE_QA_DIR") {
        let output = std::path::PathBuf::from(output);
        std::fs::create_dir_all(&output).unwrap();
        snapshot(
            &mut app,
            &mut renderer,
            size,
            &output.join("uv-vis-dock.png"),
        );
    }
}

/// In the default 1280 × 852 pt window the docked Vibrations tab leaves its
/// mode list and IR chart a usable body above the pinned transport.
#[tokio::test]
#[ignore = "Opt-in renderer bounds; RESHIKI_PERF_RENDERER selects the backend"]
async fn docked_vibrations_keeps_a_usable_body_at_852_pt() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let size = Size::new(1280., 852.);
    let (mut app, _) = App::new();
    fixture(&mut app, &renderer, size);
    act(&mut app, palette::Action::View(View::Vibrations));
    let bounds = measure(&app, &renderer, size);
    let (dock, body) = (bounds.dock.unwrap(), bounds.body.unwrap());
    assert!(body.height >= 160., "{bounds:?}");
    assert!(body.is_within(&dock), "{bounds:?}");
    let status = bounds.status.expect("window status bar");
    assert!((dock.y + dock.height - status.y).abs() < 1., "{bounds:?}");
}
