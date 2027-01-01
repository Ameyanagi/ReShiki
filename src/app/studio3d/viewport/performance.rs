//! Opt-in timings from a mouse event to the finished Studio canvas geometry.
//! The optional readback also includes the offscreen renderer and pixel copy.
use super::*;
use crate::app::studio3d::{
    Action, InspectorPage, Studio, handle_studio_local_action, structure::Preset, view,
};
use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
use iced::widget::canvas::Program;
use std::hint::black_box;

#[cfg(feature = "xtb")]
#[tokio::test]
async fn live_md_bypasses_single_use_tiles_and_restores_static_shading() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("headless renderer");
    let bounds = Rectangle::with_size(Size::new(380., 310.));
    let mut silicon = Structure::preset(Preset::Silicon);
    silicon.bake_supercell([3; 3]).unwrap();
    let studio = Studio::new(None, silicon, None, None, [1; 3]);
    let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
    let state = ViewportState::default();
    for live in [true, false] {
        vp.live_md = live;
        renderer.reset(bounds);
        let start = std::time::Instant::now();
        let layers = vp.draw_frame(&state, &renderer, &Theme::Light, bounds);
        eprintln!("216 Si, live={live}, geometry {:?}", start.elapsed());
        assert_eq!(
            crate::canvas::model_images_of(studio.image_owner) == 0,
            live
        );
        for layer in layers {
            renderer.draw_geometry(layer);
        }
        let pixels =
            Headless::screenshot(&mut renderer, Size::new(380, 310), 1., iced::Color::WHITE);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] < 190)
                .count()
                > 500
        );
    }
}

#[tokio::test]
#[ignore = "release-mode Studio motion benchmark"]
async fn manual_studio_motion() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").unwrap_or_else(|_| "tiny-skia".into());
    let readback = std::env::var("RESHIKI_PERF_READBACK").as_deref() == Ok("1");
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some(&backend),
    )
    .await
    .expect("headless renderer");
    let bounds = Rectangle::with_size(Size::new(960., 700.));
    println!(
        "Studio renderer={} readback={readback} viewport=960x700",
        renderer.name()
    );
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for (name, preset, copies, labels, button, buried) in [
        (
            "caffeine_orbit",
            Preset::Caffeine,
            [1; 3],
            LabelMode::None,
            mouse::Button::Left,
            false,
        ),
        (
            "caffeine_pan",
            Preset::Caffeine,
            [1; 3],
            LabelMode::None,
            mouse::Button::Middle,
            false,
        ),
        (
            "caffeine_buried_orbit",
            Preset::Caffeine,
            [1; 3],
            LabelMode::None,
            mouse::Button::Left,
            true,
        ),
        (
            "caffeine_buried_pan",
            Preset::Caffeine,
            [1; 3],
            LabelMode::None,
            mouse::Button::Middle,
            true,
        ),
        (
            "platinum_orbit",
            Preset::Pt111Slab,
            [1; 3],
            LabelMode::None,
            mouse::Button::Left,
            false,
        ),
        (
            "platinum_repeat",
            Preset::Pt111Slab,
            [3, 3, 1],
            LabelMode::None,
            mouse::Button::Left,
            false,
        ),
        (
            "platinum_labels",
            Preset::Pt111Slab,
            [3, 3, 1],
            LabelMode::Elements,
            mouse::Button::Left,
            false,
        ),
        (
            "silicon_orbit",
            Preset::Silicon,
            [4; 3],
            LabelMode::None,
            mouse::Button::Left,
            false,
        ),
    ] {
        let mut studio = Studio::new(None, Structure::preset(preset), None, None, copies);
        studio.label_mode = labels;
        if buried {
            studio.page = InspectorPage::Analyze;
            studio.show_buried_volume = true;
            assert!(studio.buried_volume_result().is_some());
        }
        let mut state = ViewportState::default();
        let mut send = |studio: &mut Studio, event, position| {
            let viewport = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
            if let Some(action) = viewport.update(
                &mut state,
                &iced::Event::Mouse(event),
                bounds,
                mouse::Cursor::Available(position),
            ) && let Some(message) = action.into_inner().0
            {
                handle_studio_local_action(studio, Action::Viewport(message));
            }
            renderer.reset(bounds);
            let viewport = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
            let layers = viewport.draw_frame(&state, &renderer, &Theme::Light, bounds);
            if readback {
                for layer in layers {
                    renderer.draw_geometry(layer);
                }
                black_box(Headless::screenshot(
                    &mut renderer,
                    Size::new(960, 700),
                    1.,
                    iced::Color::WHITE,
                ));
            } else {
                black_box(layers);
            }
        };
        let mut position = bounds.center();
        send(&mut studio, mouse::Event::ButtonPressed(button), position);
        let mut times = Vec::new();
        for i in 1..=65 {
            let t = i as f32 * 0.068;
            position = bounds.center() + iced::Vector::new(t.sin() * 130., (t * 1.7).sin() * 68.);
            let start = std::time::Instant::now();
            send(
                &mut studio,
                mouse::Event::CursorMoved { position },
                position,
            );
            if i > 5 {
                times.push(start.elapsed().as_secs_f64() * 1000.);
            }
        }
        send(&mut studio, mouse::Event::ButtonReleased(button), position);
        times.sort_by(f64::total_cmp);
        let n = times.len();
        println!(
            "PERF,{name},{n},{:.4},{:.4},{:.4}",
            times[n / 2],
            times[n * 95 / 100],
            times.iter().sum::<f64>() / n as f64
        );
    }
}
