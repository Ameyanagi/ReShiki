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
            viewer.geometry().unwrap().frame.positions_angstrom,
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

/// The path box reopens as it first opened, and Reset goes there, even
/// after the drawing's model turned while another row showed.
#[test]
fn the_path_box_reopens_and_resets_to_its_own_opening_view() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let opening = app.xtb_irc_view().unwrap();
    let a = app.tab.doc.science.results[0].result.clone();
    let b = Arc::new((*a).clone());
    let attachment = app.tab.doc.science.results[0].attachment;
    app.tab
        .doc
        .science
        .results
        .push(reshiki::science::Stored::new(attachment, false, b.clone()));
    let show = |app: &mut App, result: &Arc<CalcResult>| {
        app.tab.xtb.palette.show(result);
        app.xtb_irc_viewer_sync();
    };
    let turned = reshiki::models3d::turn(opening.rotation, 60., 20., false);
    for model in &mut app.tab.doc.models {
        model.rotation = turned;
    }
    show(&mut app, &b);
    assert_eq!(
        app.xtb_irc_view().unwrap().rotation,
        turned,
        "B opens as the model is now"
    );
    show(&mut app, &a);
    assert_eq!(
        app.xtb_irc_view(),
        Some(opening),
        "untouched A reopens as it opened"
    );
    ts(&mut app, TsAction::IrcView(Action::Zoom(2.)));
    show(&mut app, &b);
    show(&mut app, &a);
    ts(&mut app, TsAction::IrcView(Action::Reset));
    assert_eq!(
        app.xtb_irc_view(),
        Some(opening),
        "Reset returns to A's opening"
    );
}

/// A row first shown as NEB keeps no camera: when its Path box first shows,
/// it opens as the drawing's model is then, not as it was on NEB.
#[test]
fn a_row_shown_as_neb_opens_its_box_as_the_model_is_when_it_shows() {
    use super::super::Profile;
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let a = app.tab.doc.science.results[0].result.clone();
    // B's IRC reached neither end, so B shows as NEB first.
    let mut b = (*a).clone();
    let search = b.run.as_mut().unwrap().transition_state.as_mut().unwrap();
    let path = search.irc.as_mut().unwrap();
    path.completed = [false; 2];
    path.reached = [IrcEndpoint::Other; 2];
    let b = Arc::new(b);
    let attachment = app.tab.doc.science.results[0].attachment;
    app.tab
        .doc
        .science
        .results
        .push(reshiki::science::Stored::new(attachment, false, b.clone()));
    let show = |app: &mut App, result: &Arc<CalcResult>| {
        app.tab.xtb.palette.show(result);
        app.xtb_irc_viewer_sync();
    };
    show(&mut app, &b);
    assert_eq!(app.xtb_profile(&b), Profile::Neb);
    let shown = app.xtb_irc_view().unwrap();
    let turned = reshiki::models3d::turn(shown.rotation, 60., 20., false);
    for model in &mut app.tab.doc.models {
        model.rotation = turned;
    }
    show(&mut app, &a);
    show(&mut app, &b);
    ts(&mut app, TsAction::Profile(Profile::Irc));
    assert_eq!(app.xtb_irc_view().unwrap().rotation, turned);
}

/// A row first selected while the dock is collapsed keeps no camera: when
/// the dock opens, its box opens as the drawing's model is then.
#[test]
fn a_row_selected_in_a_collapsed_dock_opens_its_box_as_the_model_is_when_it_shows() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let a = app.tab.doc.science.results[0].result.clone();
    let b = Arc::new((*a).clone());
    let attachment = app.tab.doc.science.results[0].attachment;
    app.tab
        .doc
        .science
        .results
        .push(reshiki::science::Stored::new(attachment, false, b.clone()));
    app.xtb.dock.inspector = false;
    app.tab.xtb.palette.collapsed = true;
    app.tab.xtb.palette.show(&b);
    app.xtb_irc_viewer_sync();
    let shown = app.xtb_irc_view().unwrap();
    let turned = reshiki::models3d::turn(shown.rotation, 60., 20., false);
    for model in &mut app.tab.doc.models {
        model.rotation = turned;
    }
    app.xtb_irc_viewer_sync();
    app.tab.xtb.palette.collapsed = false;
    app.xtb_irc_viewer_sync();
    assert_eq!(app.xtb_irc_view().unwrap().rotation, turned);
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
        geometries: frames.clone(),
        view,
        reach,
        surface: None,
        fit: (path.ts_index, None),
        moving: true,
        frame,
        caption: None,
        margin: 0.,
        arrows: None,
        doc: Document::default(),
        kept: Arc::default(),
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
    let (boxed, plots) = (center("xtb-irc-viewer"), center("xtb-ts-path-profile"));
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

/// A registered path orbital: an octahedron `half` Å out from the frame's
/// centre of mass of its atoms, far wider than the molecule.
fn diffuse(frame: &EnergyProfileGeometry, half: f32) -> Figure {
    use reshiki::models3d::surface::{OrbitalRef, draw};
    let mesh = octahedron(frame, half);
    let key = format!("path:viewer-diffuse-{half}");
    draw::register_path(key.clone(), Arc::new([mesh.clone(), mesh]));
    Figure {
        orbital: OrbitalRef {
            result: key,
            spin: reshiki::qcdata::Spin::Alpha,
            index: 0,
        },
        iso: 0.05,
        look: Default::default(),
        snapshot: None,
    }
}

/// An octahedron `half` Å out from the centre of `frame`'s atoms, its upper
/// lobes positive and its lower ones negative.
fn octahedron(frame: &EnergyProfileGeometry, half: f32) -> reshiki::models3d::surface::mesh::Mesh {
    use reshiki::models3d::surface::mesh::Mesh;
    let points = &frame.frame.positions_angstrom;
    let n = points.len() as f32;
    let [x, y, z] = points.iter().fold([0_f32; 3], |[a, b, c], p| {
        [
            a + p[0] as f32 / n,
            b + p[1] as f32 / n,
            c + p[2] as f32 / n,
        ]
    });
    let positions = vec![
        [x + half, y, z],
        [x - half, y, z],
        [x, y + half, z],
        [x, y - half, z],
        [x, y, z + half],
        [x, y, z - half],
    ];
    let normals = positions
        .iter()
        .map(|[a, b, c]| [(a - x) / half, (b - y) / half, (c - z) / half])
        .collect();
    Mesh {
        positions,
        normals,
        triangles: vec![
            [0, 2, 4],
            [2, 1, 4],
            [1, 3, 4],
            [3, 0, 4],
            [2, 0, 5],
            [1, 2, 5],
            [3, 1, 5],
            [0, 3, 5],
        ],
        // One sign per triangle: upper lobes positive, lower negative.
        positive: vec![true, true, true, true, false, false, false, false],
        orbital: vec![],
        esp: None,
        truncated: false,
    }
}

/// A diffuse orbital stays inside the box on every frame, at one scale
/// across the path; without an orbital, the fit is the atoms' alone.
#[test]
fn a_diffuse_orbital_stays_inside_the_box_at_one_scale() {
    use reshiki::scene::Primitive;
    let path = crate::app::xtb::ts::orbital_diagram::evidence::claisen();
    let frames = geometries(&path_frames(&path, None).unwrap()).unwrap();
    let reach = frames
        .iter()
        .filter_map(|g| frame_reach(g, Style::default()))
        .fold(0., f32::max);
    let ts = path.ts_index;
    let view = View {
        rotation: opening_view(&frames[ts]),
        zoom: 1.,
        style: Style::default(),
        card: true,
    };
    let (width, height) = (240., 200.);
    let viewer = |frame: usize, surface: Option<Figure>, fit: Option<Figure>| Viewer {
        geometries: frames.clone(),
        view,
        reach,
        surface,
        fit: (ts, fit),
        moving: false,
        frame,
        caption: None,
        margin: 0.,
        arrows: None,
        doc: Document::default(),
        kept: Arc::default(),
    };
    // The scale a frame draws at: its widest ball.
    let scale = |ink: &[Primitive]| {
        ink.iter()
            .filter_map(|p| match p {
                Primitive::Sphere { radius, .. } => Some(*radius),
                _ => None,
            })
            .fold(0., f32::max)
    };
    // The orbital selected in the box, at the saddle and on each frame.
    let fit = diffuse(&frames[ts], 7.);
    let mut scales = vec![];
    for k in (0..frames.len()).step_by(20).chain([ts, frames.len() - 1]) {
        let ink = viewer(
            k,
            Some(diffuse(&frames[k], 6.5 + 0.5 * (k % 3) as f32)),
            Some(fit.clone()),
        )
        .ink(width, height, false);
        let drawn: Vec<Primitive> = ink
            .iter()
            .filter(|p| !matches!(p, Primitive::Card { .. }))
            .cloned()
            .collect();
        assert!(
            drawn.iter().any(|p| matches!(p, Primitive::Surface { .. })),
            "frame {k} draws the orbital"
        );
        let (lo, hi) = reshiki::scene::bounds(&drawn);
        assert!(
            lo.x >= -0.5 && lo.y >= -0.5 && hi.x <= width + 0.5 && hi.y <= height + 0.5,
            "frame {k}: {lo:?}–{hi:?} leaves the {width}×{height} box"
        );
        // Against the same frame's atoms alone: the orbital's growth.
        let atoms = scale(&viewer(k, None, None).ink(width, height, false));
        scales.push(scale(&ink) / atoms);
    }
    assert!(scales[0] < 0.99, "the orbital grows the fit: {scales:?}");
    // Each frame's own orbital moves the camera a little (under 0.2%); a
    // growth taken from it would differ by about 7% across these orbitals.
    assert!(
        scales.windows(2).all(|w| (w[0] / w[1] - 1.).abs() < 5e-3),
        "one growth for every frame: {scales:?}"
    );
    // No orbital to fit: growth 1, even with an orbital drawn.
    let atoms = scale(&viewer(ts, None, None).ink(width, height, false));
    let handed = scale(&viewer(ts, Some(diffuse(&frames[ts], 7.)), None).ink(width, height, false));
    assert!((handed - atoms).abs() < 1e-4, "{handed} against {atoms}");
}

/// A long molecule at the smallest amplitude still shows an arrow for each
/// atom that moves, at least the box's shortest length, with a head that
/// fits its shaft and stays within the arrowhead's limits.
#[test]
fn a_long_molecule_at_a_small_amplitude_still_shows_its_arrows() {
    // Ten carbons in a row: about 13.5 Å end to end.
    let positions: Vec<[f64; 3]> = (0..10).map(|i| [1.5 * f64::from(i), 0., 0.]).collect();
    let geometry = EnergyProfileGeometry {
        frame: reshiki::qcdata::Frame {
            numbers: vec![6; 10],
            positions_angstrom: positions.clone(),
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        },
        bonds: (0..9).map(|i| [i, i + 1]).collect(),
        forming: vec![],
        breaking: vec![],
    };
    // The end atoms move across the chain; the middle barely moves.
    let mut vector = vec![0.; 30];
    vector[1] = 1.;
    vector[28] = -0.8;
    vector[14] = 0.01;
    let reach = frame_reach(&geometry, Style::default()).unwrap();
    let viewer = Viewer {
        fit: (0, None),
        arrows: Some(Arrows {
            positions: Arc::from([positions]),
            vector: vector.into(),
            amplitude: 0.1,
        }),
        geometries: Arc::from([geometry.clone()]),
        view: View {
            rotation: opening_view(&geometry),
            zoom: 1.,
            style: Style::default(),
            card: true,
        },
        reach,
        surface: None,
        moving: false,
        frame: 0,
        caption: Some("Mode 1".into()),
        margin: ARROW_PX,
        doc: Document::default(),
        kept: Arc::default(),
    };
    let (_, arrows) = viewer.parts(200., 150., false).unwrap();
    assert_eq!(arrows.len(), 2, "both moving ends, not the still middle");
    for arrow in &arrows {
        let [start, end] = [arrow.path.first(), arrow.path.last()].map(|c| match c {
            Some(
                reshiki::graphics::PathCommand::Move(p) | reshiki::graphics::PathCommand::Line(p),
            ) => *p,
            other => panic!("{other:?}"),
        });
        assert!(
            start.distance(end) >= ARROW_PX - 1e-3,
            "{}",
            start.distance(end)
        );
        let heads = arrow.heads.unwrap();
        assert!((0.5..=5.).contains(&heads.head_length_pt), "{heads:?}");
        assert!(heads.head_width_pt >= 0.25, "{heads:?}");
    }
}

/// A straight 100-carbon chain fills the box end to end; its end atoms'
/// arrows, stretched to the shortest visible length, still end inside it.
#[test]
fn arrows_stretched_at_the_chain_ends_stay_inside_the_box() {
    let positions: Vec<[f64; 3]> = (0..100).map(|i| [1.5 * f64::from(i), 0., 0.]).collect();
    let geometry = EnergyProfileGeometry {
        frame: reshiki::qcdata::Frame {
            numbers: vec![6; 100],
            positions_angstrom: positions.clone(),
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        },
        bonds: (0..99).map(|i| [i, i + 1]).collect(),
        forming: vec![],
        breaking: vec![],
    };
    // The end atoms move outward along the chain.
    let mut vector = vec![0.; 300];
    vector[0] = -1.;
    vector[297] = 1.;
    let reach = frame_reach(&geometry, Style::default()).unwrap();
    // A square box: the chain spans 92% of it, 6 px short of each edge.
    let (width, height) = (150., 150.);
    let viewer = Viewer {
        fit: (0, None),
        arrows: Some(Arrows {
            positions: Arc::from([positions]),
            vector: vector.into(),
            amplitude: 0.1,
        }),
        geometries: Arc::from([geometry.clone()]),
        view: View {
            // Unturned: the chain lies along the box's width, end to end.
            rotation: [1., 0., 0., 0.],
            zoom: 1.,
            style: Style::default(),
            card: true,
        },
        reach,
        surface: None,
        moving: false,
        frame: 0,
        caption: Some("Mode 1".into()),
        margin: ARROW_PX,
        doc: Document::default(),
        kept: Arc::default(),
    };
    let (_, arrows) = viewer.parts(width, height, false).unwrap();
    assert_eq!(arrows.len(), 2);
    for arrow in &arrows {
        let Some(reshiki::graphics::PathCommand::Line(tip)) = arrow.path.last() else {
            panic!("{:?}", arrow.path);
        };
        assert!(
            (0.0..=width).contains(&tip.x) && (0.0..=height).contains(&tip.y),
            "tip {tip:?} leaves the {width}×{height} box"
        );
    }
}

/// A click on another tab's box just after a click on this one is a single
/// click there: the box's pointer starts over with its owner, and only a
/// second click on the same box resets it.
#[tokio::test]
#[ignore = "Opt-in renderer focus check"]
async fn a_click_on_another_tabs_box_is_not_a_double_click() {
    use iced::advanced::renderer::Headless;
    use iced_runtime::{UserInterface, user_interface::Cache};
    let size = iced::Size::new(400., 300.);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let (app, _) = super::super::super::tests::irc_profile::finished();
    let mut cache = Cache::new();
    let mut click = |owner: u64| {
        let viewer = app.xtb_irc_viewer().expect("the box");
        let mut ui = UserInterface::build(
            element(viewer, iced::Length::Fixed(300.), 200., owner),
            size,
            std::mem::take(&mut cache),
            &mut renderer,
        );
        let mut messages = vec![];
        ui.update(
            &[
                iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ],
            mouse::Cursor::Available(Point::new(100., 100.)),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        cache = ui.into_cache();
        messages
            .iter()
            .filter(|m| {
                matches!(
                    m,
                    Message::Xtb(XtbAction::Ts(TsAction::IrcView(Action::Reset)))
                )
            })
            .count()
    };
    assert_eq!(click(1), 0, "one click on box A");
    assert_eq!(click(2), 0, "Ctrl+Tab, then one click on box B");
    assert_eq!(click(2), 1, "a second click on B is a double-click");
}

/// A box dragged round while its path plays draws at the turning
/// resolution; released, the same phase in the same view is sharp again.
#[test]
fn a_released_drag_draws_the_playing_box_sharp_again() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    ts(&mut app, TsAction::PlayIrc);
    assert!(app.xtb_irc_playing());
    let viewer = app.xtb_irc_viewer().unwrap();
    let theme = reshiki::canvas_theme::CanvasTheme::Light;
    let dragged = viewer.image(240., 200., true, theme);
    assert_eq!(dragged.oversample(), 1., "dragged");
    let released = viewer.image(240., 200., false, theme);
    assert_eq!(released.oversample(), 2., "released");
    assert!(released.same(&dragged), "the same kept image");
}

/// Scrubbed end to end, a long space-filling path's box keeps its images
/// within budget: the frames shown longest ago go, the latest stay.
#[test]
fn a_long_path_keeps_its_box_images_in_budget() {
    let (app, _) = super::super::super::tests::irc_profile::finished();
    let mut viewer = app.xtb_irc_viewer().unwrap();
    viewer.view.style = Style::SpaceFilling;
    let theme = reshiki::canvas_theme::CanvasTheme::Light;
    let one = viewer.image(240., 200., false, theme).bytes();
    // Long enough that its images would fill the budget three times over.
    let frames = 3 * KEPT_BUDGET / one + 1;
    let frame = viewer.geometry().unwrap().clone();
    viewer.geometries = std::iter::repeat_n(frame, frames).collect();
    let mut last = None;
    for k in 0..frames {
        viewer.frame = k;
        last = Some(viewer.image(240., 200., false, theme));
    }
    let last = last.unwrap();
    let kept = viewer.kept.lock().unwrap();
    let held: usize = kept.images.iter().flatten().map(|(i, ..)| i.bytes()).sum();
    println!("{frames} frames: {held} held");
    assert!(held <= KEPT_BUDGET, "{held} bytes held");
    assert!(held > KEPT_BUDGET / 2, "{held} bytes held");
    assert!(kept.images[0].is_none(), "the first frame went");
    drop(kept);
    assert!(
        viewer.image(240., 200., false, theme).same(&last),
        "the last stays"
    );
}

/// A kept image counts at least the heap a copy of it really takes, a
/// space-filling ball's contact outlines included. The allocator's counters
/// are process-wide, so this runs alone:
/// `cargo test --features xtb --bin reshiki -- --ignored --test-threads=1 a_box_image_counts`.
#[test]
#[ignore = "Allocation measurement: run alone, the counters are process-wide"]
fn a_box_image_counts_at_least_the_heap_its_copy_takes() {
    let (app, _) = super::super::super::tests::irc_profile::finished();
    let mut viewer = app.xtb_irc_viewer().unwrap();
    viewer.view.style = Style::SpaceFilling;
    let image = viewer.image(240., 200., false, reshiki::canvas_theme::CanvasTheme::Light);
    let one = image.bytes();
    let before = crate::allocation_metrics::snapshot().live_bytes;
    let copy = image.primitives().to_vec();
    let copied = crate::allocation_metrics::snapshot().live_bytes - before;
    drop(copy);
    println!("space-filling frame: {one} bytes counted, {copied} copied");
    assert!(one >= copied, "{one} bytes counted, {copied} copied");
}

/// A tab in the background keeps its boxes' cameras, not their frames:
/// only the shown tab's boxes hold kept images or cached pixels. Back, its
/// box opens as left.
#[test]
fn a_background_tab_keeps_its_box_camera_not_its_frames() {
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    ts(&mut app, TsAction::IrcView(Action::Turn(40., 10.)));
    let view = app.xtb_irc_view().unwrap();
    // Scrubbed and drawn: its frames' pixels sit in the shared image cache.
    let mut viewer = app.xtb_irc_viewer().unwrap();
    let theme = reshiki::canvas_theme::CanvasTheme::Light;
    let mut owner = 0;
    for frame in 0..viewer.geometries.len() {
        viewer.frame = frame;
        let image = viewer.image(240., 200., false, theme);
        assert!(image.rasterize(theme), "frame {frame} rasterized");
        owner = image.owner();
    }
    assert!(crate::canvas::model_images_of(owner) > 0, "pixels cached");
    // The next view drops the last frame's widgets, and their box with them.
    drop(viewer);
    let (origin, index) = (app.tab.id, app.tabs.active);
    app.add_tab();
    assert_eq!(
        crate::canvas::model_images_of(owner),
        0,
        "the left tab's pixels leave the cache"
    );
    let left = app.tabs.background.iter().find(|t| t.id == origin).unwrap();
    let state = &left.xtb.palette.irc_viewer;
    assert!(
        state.frames.is_none() && state.vibration.is_none(),
        "no frames"
    );
    assert!(!state.views.is_empty(), "its camera stays");
    app.select_tab(index);
    app.xtb_irc_viewer_sync();
    assert_eq!(app.xtb_irc_view(), Some(view));
}

#[test]
fn the_box_keeps_each_phase_image_for_its_view() {
    let mut app = crate::app::xtb::vibrations::tests::opened();
    let images = |app: &App| {
        (0..)
            .map_while(|phase| app.xtb_vibration_viewer(phase, "Mode 1".into(), Some(0.4), true))
            .map(|viewer| {
                viewer.image(240., 180., false, reshiki::canvas_theme::CanvasTheme::Light)
            })
            .collect::<Vec<_>>()
    };
    let first = images(&app);
    assert!(first.len() > 10, "{} phases", first.len());
    let again = images(&app);
    assert!(
        first.iter().zip(&again).all(|(a, b)| a.same(b)),
        "the next loop draws no phase again"
    );
    ts(&mut app, TsAction::IrcView(Action::Turn(30., 0.)));
    let turned = images(&app);
    assert!(
        first.iter().zip(&turned).all(|(a, b)| !a.same(b)),
        "a turned box draws every phase again"
    );
}

/// Draw every phase of the shown vibration's box; its pixels' owner.
fn drawn_vibration(app: &App) -> u64 {
    let theme = reshiki::canvas_theme::CanvasTheme::Light;
    let mut owner = 0;
    for phase in 0.. {
        let Some(viewer) = app.xtb_vibration_viewer(phase, "Mode".into(), Some(0.4), true) else {
            break;
        };
        let image = viewer.image(240., 180., false, theme);
        assert!(image.rasterize(theme), "phase {phase} rasterized");
        owner = image.owner();
    }
    assert!(crate::canvas::model_images_of(owner) > 0, "pixels cached");
    owner
}

/// A box replaced by the next mode's takes its pixels with it, and leaving
/// frees the second's.
#[test]
fn a_replaced_box_leaves_no_pixels_behind() {
    use crate::app::xtb::vibrations::Action as Vib;
    let mut app = crate::app::xtb::vibrations::tests::opened();
    let first = drawn_vibration(&app);
    let _ = app.update(Message::Xtb(XtbAction::Vibrations(Vib::Mode(1))));
    assert_eq!(
        crate::canvas::model_images_of(first),
        0,
        "mode 1's pixels go"
    );
    let second = drawn_vibration(&app);
    assert_ne!(first, second);
    app.tab.xtb.palette.irc_viewer.leave();
    assert_eq!(
        crate::canvas::model_images_of(second),
        0,
        "mode 2's go on leave"
    );
}

/// Closing the dock frees its boxes' pixels.
#[test]
fn closing_the_dock_leaves_no_pixels_behind() {
    let mut app = crate::app::xtb::vibrations::tests::opened();
    let owner = drawn_vibration(&app);
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Close,
    )));
    assert_eq!(crate::canvas::model_images_of(owner), 0);
}

/// A tab reset (a new document in it) frees its boxes' pixels.
#[test]
fn a_reset_tab_leaves_no_pixels_behind() {
    let mut app = crate::app::xtb::vibrations::tests::opened();
    let owner = drawn_vibration(&app);
    app.reset_tab();
    assert_eq!(crate::canvas::model_images_of(owner), 0);
}

/// Play in: Canvas puts Animate IRC in a temporary box under the reaction
/// arrow; the export draws the path as the box shows it.
#[test]
fn animate_irc_on_the_canvas_sits_under_the_arrow_and_the_export_uses_the_view() {
    use crate::app::animation::PlayIn;
    let (mut app, arrow) = super::super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    ts(&mut app, TsAction::PlayIn(PlayIn::Canvas));
    ts(&mut app, TsAction::PlayIrc);
    let preview = app.xtb_canvas_preview().expect("a box on the canvas");
    let arrow = app.tab.doc.arrows.iter().find(|a| a.id == arrow).unwrap();
    let middle = (arrow.start.x + arrow.end.x) / 2.;
    assert!((((preview.lo.x + preview.hi.x) / 2.) - middle).abs() < 1e-3);
    assert!(
        preview.lo.y > arrow.start.y.max(arrow.end.y),
        "under the arrow"
    );
    assert!(app.xtb_plays_on_canvas());
    // The GIF draws the path as the box shows it, turned or reset.
    let opened = app.xtb_irc_view().unwrap();
    ts(&mut app, TsAction::IrcView(Action::Turn(-40., 30.)));
    let view = app.xtb_irc_view().unwrap();
    assert_ne!(view.rotation, opened.rotation, "the turn turned the box");
    let source = app.xtb_irc_gif_source().unwrap();
    let model = &source.doc.models[source.model];
    assert_eq!(model.rotation, view.rotation);
    assert_eq!(model.perspective, 0., "without perspective, as the box");
    assert_eq!(source.zoom, 1.);
    ts(&mut app, TsAction::IrcView(Action::Zoom(2.)));
    assert_eq!(
        app.xtb_irc_gif_source().unwrap().zoom,
        2.,
        "zoomed as the box"
    );
    ts(&mut app, TsAction::IrcView(Action::Reset));
    let source = app.xtb_irc_gif_source().unwrap();
    assert_eq!(source.doc.models[source.model].rotation, opened.rotation);
    // Pausing ends the preview.
    ts(&mut app, TsAction::PlayIrc);
    assert!(app.xtb_canvas_preview().is_none());
}

/// "Playing on the canvas" is a node screen readers hear, not bare text.
#[tokio::test]
#[ignore = "Opt-in renderer check: needs a graphics adapter"]
async fn playing_on_the_canvas_is_a_named_node() {
    let ui = crate::app::xtb::ts::card::tests::ViewHarness::new().await;
    let snapshot = ui.inspect(on_canvas());
    assert!(
        snapshot
            .semantics
            .nodes
            .iter()
            .any(|node| node.id == "xtb-plays-on-canvas" && node.name == ON_CANVAS),
        "{:?}",
        snapshot.semantics.nodes
    );
}

/// The canvas box's image now, as RGBA pixels.
fn canvas_pixels(app: &App) -> Vec<u8> {
    match app.xtb_canvas_preview().expect("a box on the canvas").image {
        iced::widget::image::Handle::Rgba { pixels, .. } => pixels.to_vec(),
        other => panic!("{other:?}"),
    }
}

/// On the canvas, a path frame follows its orbital: a mesh arriving for a
/// frame drawn without one, another orbital, or none, draws it again.
#[test]
fn the_canvas_box_follows_the_path_orbital_and_its_meshes() {
    use crate::app::animation::PlayIn;
    use crate::app::xtb::ts::orbital_diagram::{
        Action as Diagram,
        tests::{HOMO, act, sample_key, surface_app},
    };
    use reshiki::models3d::surface::draw;
    let (mut app, result, diagram) = surface_app();
    app.viewport = iced::Size::new(1440., 900.);
    // An isovalue no other test uses: the meshes registered here, process
    // wide, are this test's alone.
    let _ = app.update(Message::Xtb(XtbAction::Orbitals(
        crate::app::xtb::orbitals::Action::Iso(0.0437),
    )));
    ts(&mut app, TsAction::PlayIn(PlayIn::Canvas));
    act(&mut app, Diagram::Select(Some(HOMO)));
    if !app.xtb_irc_playing() {
        ts(&mut app, TsAction::PlayIrc);
    }
    let frame = app.xtb_irc_frame();
    let path = super::super::saved(&result).unwrap();
    let iso = app.tab.xtb.orbitals.appearance().0;
    let geometry = app.xtb_irc_viewer().unwrap().geometry().unwrap().clone();
    // Meshes for every sample of `orbital`, `half` Å out.
    let build = |orbital: usize, half: f32| {
        let mesh = octahedron(&geometry, half);
        for k in 0..diagram.frames.len() {
            draw::register_path(
                sample_key(&diagram, path, orbital, k, iso),
                Arc::new([mesh.clone(), mesh.clone()]),
            );
        }
    };
    // Any message: the box syncs after each.
    let nudge = |app: &mut App| ts(app, TsAction::IrcView(Action::Shown(true)));
    nudge(&mut app);
    let without = canvas_pixels(&app);
    build(HOMO, 3.);
    nudge(&mut app);
    let homo = canvas_pixels(&app);
    assert_ne!(homo, without, "the arrived mesh is drawn");
    build(HOMO - 1, 1.5);
    act(&mut app, Diagram::Select(Some(HOMO - 1)));
    assert_ne!(canvas_pixels(&app), homo, "the other orbital is drawn");
    act(&mut app, Diagram::Select(None));
    assert_eq!(canvas_pixels(&app), without, "no orbital");
    assert_eq!(app.xtb_irc_frame(), frame, "one frame throughout");
}

/// A long path's frames all fit the box's budget, by drawing them softer;
/// a short one's are one pixel per screen point. None is too large for
/// iced to upload at once, even zoomed in.
#[test]
fn the_canvas_box_frames_fit_its_budget() {
    let bytes = |width: f32, height: f32, scale: f32| {
        4. * (width * scale).round() * (height * scale).round()
    };
    // 6 × 4.5 bonds of 42 units.
    let (width, height) = (252., 189.);
    let scale = canvas_scale(width, height, 2., 200);
    assert!(scale < 2., "softer");
    assert!(200. * bytes(width, height, scale) <= CANVAS_BUDGET as f32);
    assert_eq!(canvas_scale(width, height, 1., 24), 1.);
    let scale = canvas_scale(width, height, 3.5, 1);
    assert!(bytes(width, height, scale) < 2. * 1024. * 1024.);
}

/// Leaving the tab drops the canvas box and its frames.
#[test]
fn leaving_the_tab_drops_the_canvas_box_frames() {
    use crate::app::animation::PlayIn;
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    ts(&mut app, TsAction::PlayIn(PlayIn::Canvas));
    ts(&mut app, TsAction::PlayIrc);
    assert!(app.xtb_canvas_preview().is_some());
    let origin = app.tab.id;
    app.add_tab();
    let left = app.tabs.background.iter().find(|t| t.id == origin).unwrap();
    assert!(left.xtb.palette.irc_viewer.canvas.is_none());
}
