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
        assert!(!viewer.ink(240., 200.).is_empty());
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
    let (mut app, _) = super::super::super::tests::irc_profile::finished();
    let _ = app.update(Message::Xtb(XtbAction::Palette(
        crate::app::xtb::palette::Action::Show,
    )));
    ts(&mut app, TsAction::IrcView(Action::Turn(-30., 25.)));
    ts(&mut app, TsAction::IrcView(Action::Zoom(2.)));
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
    assert!((placed.reach - reach / 2.).abs() < 1e-5);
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
