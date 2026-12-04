use super::*;
use crate::app::xtb::Action as XtbAction;
use crate::app::xtb::ts::Action as TsAction;

fn ts(app: &mut App, action: TsAction) {
    let _ = app.update(Message::Xtb(XtbAction::Ts(action)));
}

fn saved_path(app: &App) -> reshiki::qcdata::IrcPath {
    super::super::saved(&app.tab.doc.science.results[0].result)
        .unwrap()
        .clone()
}

/// What the box draws, as the file keeps it: f32 coordinates.
fn kept(frame: &reshiki::qcdata::Frame) -> Vec<[f64; 3]> {
    frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|v| f64::from(v as f32)))
        .collect()
}

#[test]
fn animate_irc_plays_in_the_box_and_never_changes_the_drawing() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let drawing = app.tab.doc.clone();
    ts(&mut app, TsAction::PlayIrc);
    assert!(app.xtb_irc_playing());
    for _ in 0..4 {
        assert!(
            std::ptr::eq(app.display_document(), &app.tab.doc),
            "the canvas shows the drawing itself"
        );
        assert_eq!(app.tab.doc, drawing, "no model takes the path");
        ts(&mut app, TsAction::IrcTick);
    }
    assert!(app.xtb_irc_viewer().is_some(), "the box plays instead");
}

#[test]
fn the_box_shows_the_frame_animate_irc_is_on() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let path = saved_path(&app);
    // Before Animate IRC the box shows the saddle.
    let viewer = app.xtb_irc_viewer().unwrap();
    assert_eq!(viewer.frame, path.ts_index);
    for frame in 0..path.steps() {
        ts(&mut app, TsAction::IrcSeek(frame));
        let viewer = app.xtb_irc_viewer().unwrap();
        assert_eq!(viewer.frame, frame);
        assert_eq!(
            viewer.geometry.frame.positions_angstrom,
            kept(&path.frame(frame).unwrap())
        );
        assert!(!viewer.ink(240., 200., false).is_empty());
    }
}

#[test]
fn the_box_slider_and_readout_share_one_frame_before_play() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let path = saved_path(&app);
    let saddle = path.ts_index;
    assert_eq!(app.xtb_irc_frame(), None, "nothing plays yet");
    assert_eq!(app.xtb_irc_shown_frame(), Some(saddle));
    let viewer = app.xtb_irc_viewer().unwrap();
    assert_eq!(viewer.frame, saddle);
    assert!(
        viewer.name().starts_with(&format!(
            "3D view of IRC frame {} of {}",
            saddle + 1,
            path.steps()
        )),
        "{}",
        viewer.name()
    );
    // The first Right Arrow steps from the saddle, not from frame 1.
    ts(&mut app, TsAction::IrcStep(1));
    assert_eq!(app.xtb_irc_frame(), Some(saddle + 1));
    assert_eq!(app.xtb_irc_viewer().unwrap().frame, saddle + 1);
    // Animate IRC starts where everything already is.
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    ts(&mut app, TsAction::PlayIrc);
    assert_eq!(app.xtb_irc_frame(), Some(saddle));
    assert_eq!(app.xtb_irc_viewer().unwrap().frame, saddle);
}

#[test]
fn the_box_view_outlives_an_edit_that_copies_the_result() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    ts(&mut app, TsAction::IrcView(Action::Turn(40., 12.)));
    ts(&mut app, TsAction::IrcView(Action::Zoom(2.)));
    let turned = app.xtb_irc_view().unwrap();
    // Deleting the reaction arrow copies the result to drop its link
    // (`science::prune`): a new Arc, the same result.
    let stored = &mut app.tab.doc.science.results[0];
    stored.result = Arc::new((*stored.result).clone());
    app.xtb_irc_viewer_sync();
    assert_eq!(app.xtb_irc_view(), Some(turned));
}

#[test]
fn the_focused_box_keys_turn_zoom_and_reset() {
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    let press = |key: Key, modifiers: Modifiers| {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Code(Code::F24),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let initial = app.xtb_irc_view().unwrap();
    let mut apply = |key: Key, modifiers: Modifiers| {
        let message = super::key(&press(key, modifiers)).expect("the box takes this key");
        let _ = app.update(message);
        app.xtb_irc_view().unwrap()
    };
    for arrow in [
        Named::ArrowLeft,
        Named::ArrowRight,
        Named::ArrowUp,
        Named::ArrowDown,
    ] {
        assert_ne!(
            apply(Key::Named(arrow), Modifiers::empty()).rotation,
            initial.rotation
        );
        apply(Key::Named(Named::Escape), Modifiers::empty());
    }
    assert!((apply(Key::Character("+".into()), Modifiers::SHIFT).zoom - 1.1).abs() < 1e-5);
    assert!((apply(Key::Character("-".into()), Modifiers::empty()).zoom - 1.).abs() < 1e-5);
    apply(Key::Named(Named::ArrowRight), Modifiers::empty());
    assert_eq!(
        apply(Key::Character("0".into()), Modifiers::empty()),
        initial
    );
    // Shortcuts and other keys stay with the app.
    for (key, modifiers) in [
        (Key::Named(Named::ArrowRight), Modifiers::COMMAND),
        (Key::Character("0".into()), Modifiers::CTRL),
        (Key::Character("a".into()), Modifiers::empty()),
    ] {
        assert!(super::key(&press(key, modifiers)).is_none());
    }
}

#[test]
fn turning_zooming_and_resetting_the_box_view() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let initial = app.xtb_irc_view().unwrap();
    // The box opens as the drawing's model is turned.
    let atom = app
        .xtb_shown()
        .unwrap()
        .atoms
        .iter()
        .flatten()
        .next()
        .copied()
        .unwrap();
    let model = app
        .tab
        .doc
        .models
        .iter()
        .find(|m| m.linked_atoms.contains(&atom))
        .unwrap();
    assert_eq!(initial.rotation, model.rotation);
    ts(&mut app, TsAction::IrcView(Action::Turn(40., 12.)));
    ts(&mut app, TsAction::IrcView(Action::Zoom(1.5)));
    let turned = app.xtb_irc_view().unwrap();
    assert_ne!(turned.rotation, initial.rotation);
    assert_eq!(turned.zoom, 1.5);
    ts(&mut app, TsAction::IrcView(Action::Reset));
    assert_eq!(app.xtb_irc_view().unwrap(), initial);
}

#[test]
fn place_animation_copies_the_box_view() {
    // Zoomed out, the object shows the path as small as the box does; zoomed
    // in, it keeps its fit, so nothing paints past its frame.
    for (zoom, wider) in [(2., 1.), (0.5, 2.)] {
        let (mut app, _) = super::super::super::tests::irc_profile::finished();
        let _ = app.update(Message::Xtb(XtbAction::Palette(
            crate::app::xtb::palette::Action::Show,
        )));
        ts(&mut app, TsAction::IrcView(Action::Turn(-30., 25.)));
        ts(&mut app, TsAction::IrcView(Action::Zoom(zoom)));
        let view = app.xtb_irc_view().unwrap();
        let reach = app
            .tab
            .xtb
            .palette
            .irc_viewer
            .frames
            .as_ref()
            .unwrap()
            .reach;
        ts(
            &mut app,
            TsAction::Animation(crate::app::xtb::ts::path_animation::Action::Place),
        );
        let placed = app
            .tab
            .doc
            .graphics
            .iter()
            .find_map(|g| g.path_animation.as_deref())
            .expect("placed");
        assert_eq!(placed.rotation, view.rotation);
        assert_eq!((placed.style, placed.card), (view.style, view.card));
        assert!(
            (placed.reach - reach * wider).abs() < 1e-5,
            "zoom {zoom}: {} against {}",
            placed.reach,
            reach * wider
        );
    }
}

/// The box's cost per frame (ink and its raster) over the real GFN2-xTB
/// Claisen IRC, and PNGs of the reactant, saddle and product frames.
#[tokio::test]
#[ignore = "Opt-in timing and renders; set RESHIKI_IRC_BOX_EVIDENCE"]
async fn manual_irc_box_frames() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
    use iced::widget::canvas::Program;
    let directory = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_IRC_BOX_EVIDENCE").expect("RESHIKI_IRC_BOX_EVIDENCE"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let path = crate::app::xtb::ts::orbital_diagram::evidence::claisen();
    let frames = geometries(&path_frames(&path, None).unwrap()).unwrap();
    let reach = frames
        .iter()
        .filter_map(|g| frame_reach(g, Style::default()))
        .fold(0., f32::max);
    let view = View {
        rotation: opening_view(&frames[path.ts_index]),
        zoom: 1.,
        style: Style::default(),
        card: true,
    };
    let viewer = |frame: usize| Viewer {
        geometry: frames[frame].clone(),
        view,
        reach,
        surface: None,
        moving: true,
        frame,
        frames: frames.len(),
        doc: Document::default(),
    };
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let size = iced::Size::new(240., 200.);
    let bounds = Rectangle::with_size(size);
    let mut times = vec![];
    for frame in 0..frames.len() {
        let box_ = viewer(frame);
        let started = Instant::now();
        let layers = box_.draw(
            &Pointer::default(),
            &renderer,
            &iced::Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        );
        times.push(started.elapsed().as_secs_f64() * 1_000.);
        let [reactant, product] = [0, frames.len() - 1];
        if [reactant, path.ts_index, product].contains(&frame) {
            renderer.reset(bounds);
            for layer in layers {
                renderer.with_layer(bounds, |renderer| renderer.draw_geometry(layer));
            }
            let physical = iced::Size::new(480, 400);
            let pixels = Headless::screenshot(&mut renderer, physical, 2., iced::Color::WHITE);
            image::RgbaImage::from_raw(physical.width, physical.height, pixels)
                .unwrap()
                .save(directory.join(format!("box-frame-{frame:03}.png")))
                .unwrap();
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "BOX,frames={},median_ms={:.3},p95_ms={:.3}",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 95 / 100]
    );
}

/// Play and the slider stay in view in the 320 pt inspector and in short or
/// narrow bottom docks, however tall the Path tab's plots and box are.
#[tokio::test]
#[ignore = "Opt-in renderer layout check"]
async fn play_and_the_slider_stay_in_view_in_the_inspector_and_short_docks() {
    use iced::Size;
    use iced::advanced::{renderer::Headless, widget::operation};
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    for (inspector, size) in [
        (true, Size::new(1040., 680.)),
        (false, Size::new(1040., 560.)),
        (false, Size::new(720., 600.)),
    ] {
        let (mut app, _) = super::super::super::tests::irc_profile::finished();
        let _ = app.update(Message::Xtb(XtbAction::Palette(
            crate::app::xtb::palette::Action::Show,
        )));
        app.window_size = size;
        app.xtb.dock.inspector = inspector;
        app.inspector_open = inspector;
        app.inspector_tab = crate::app::InspectorTab::Predict;
        app.xtb.page = crate::app::xtb::Page::Xtb;
        app.tab.xtb.palette.view = crate::app::xtb::results::View::Path;
        app.tab.xtb.palette.collapsed = false;
        assert!(app.xtb_irc_viewer().is_some());
        let mut ui =
            iced_runtime::UserInterface::build(app.view(), size, Default::default(), &mut renderer);
        let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        for id in ["xtb-animate-irc", "xtb-animate-irc-place"] {
            let node = snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("{id} at {size:?}"));
            let visible = node
                .visible_bounds
                .unwrap_or_else(|| panic!("{id} scrolled away at {size:?}, inspector {inspector}"));
            assert!(
                (visible.height - node.bounds.height).abs() < 0.5
                    && (visible.width - node.bounds.width).abs() < 0.5,
                "{id} fully in view at {size:?}, inspector {inspector}: {node:?}"
            );
        }
    }
}

/// Left and Right go to whatever was clicked: the box turns, the plots step.
#[tokio::test]
#[ignore = "Opt-in renderer keyboard check"]
async fn left_and_right_turn_the_clicked_box_and_step_the_clicked_plots() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::keyboard::{
        self, Key, Modifiers,
        key::{Code, Named, Physical},
    };
    use iced::{Event, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    let size = Size::new(1280., 820.);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    app.window_size = size;
    app.xtb.dock.inspector = false;
    app.tab.xtb.palette.view = crate::app::xtb::results::View::Path;
    app.tab.xtb.palette.collapsed = false;
    let mut cache = Cache::new();
    let mut run = |app: &App, events: &[Event], cursor: mouse::Cursor| {
        let mut ui =
            UserInterface::build(app.view(), size, std::mem::take(&mut cache), &mut renderer);
        let mut messages = vec![];
        ui.update(
            events,
            cursor,
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        let mut collect = reshiki::accessibility::Collect::new(Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        cache = ui.into_cache();
        (messages, collect.snapshot().clone())
    };
    let (_, snapshot) = run(&app, &[], mouse::Cursor::Unavailable);
    let center = |id: &str| {
        snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.visible_bounds)
            .unwrap_or_else(|| panic!("{id} in view"))
            .center()
    };
    let (boxed, plots) = (
        center("xtb-irc-viewer-frame"),
        center("xtb-ts-path-profile"),
    );
    let click = |at: iced::Point| {
        (
            [
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(at),
        )
    };
    let arrow = |key: Named, code: Code| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modified_key: Key::Named(key),
            physical_key: Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        })
    };
    let steps = |messages: &[Message]| {
        messages
            .iter()
            .filter(|m| matches!(m, Message::Xtb(XtbAction::Ts(TsAction::IrcStep(_)))))
            .count()
    };
    // Click the box: Left and Right turn its model; the frame stays.
    let (events, cursor) = click(boxed);
    run(&app, &events, cursor);
    let frame = app.xtb_irc_shown_frame();
    for (key, code) in [
        (Named::ArrowLeft, Code::ArrowLeft),
        (Named::ArrowRight, Code::ArrowRight),
    ] {
        let rotation = app.xtb_irc_view().unwrap().rotation;
        let (messages, _) = run(&app, &[arrow(key, code)], mouse::Cursor::Available(boxed));
        assert_eq!(steps(&messages), 0, "{key:?} must not step the path");
        for message in messages {
            let _ = app.update(message);
        }
        assert_ne!(
            app.xtb_irc_view().unwrap().rotation,
            rotation,
            "{key:?} turns"
        );
        assert_eq!(app.xtb_irc_shown_frame(), frame);
    }
    // Click the plots: Right steps the paused path.
    let (events, cursor) = click(plots);
    run(&app, &events, cursor);
    let (messages, _) = run(
        &app,
        &[arrow(Named::ArrowRight, Code::ArrowRight)],
        mouse::Cursor::Available(plots),
    );
    assert_eq!(steps(&messages), 1, "the focused plots step");
}
