use super::*;
use crate::app::{App, studio3d::Structure};
use iced::advanced::renderer::{Headless, Style};
use iced::{Renderer, Size, mouse};
use iced_runtime::{UserInterface, user_interface::Cache};

#[tokio::test]
#[ignore = "Opt-in Studio viewport pixels"]
async fn studio_measurement_crosses_model_tiles_on_tiny_skia() {
    check_measurement("tiny-skia").await;
}

#[tokio::test]
#[ignore = "Opt-in Studio viewport pixels with a WGPU adapter"]
async fn studio_measurement_crosses_model_tiles_on_wgpu() {
    check_measurement("wgpu").await;
}

async fn check_measurement(backend: &str) {
    let mut renderer = <Renderer as Headless>::new(Font::DEFAULT, iced::Pixels(16.), Some(backend))
        .await
        .expect("headless renderer");
    let mut structure = Structure::empty();
    let a = structure.add_atom("O", [-0.75, 0., 0.], None);
    let b = structure.add_atom("O", [0.75, 0., 0.], Some(a));
    let mut studio = Studio::new(None, structure, None, Some([1., 0., 0., 0.]), [1; 3]);
    studio.camera.perspective = 0.;
    studio.render_style = RenderStyle::SpaceFilling;
    studio.selection = vec![a, b];
    const W: usize = 1100;
    const H: usize = 700;
    let size = Size::new(W as f32, H as f32);
    studio.viewport_size = size;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.inspector_open = false;
    app.appearance.mode = crate::appearance::Mode::Light;
    app.tab.doc.canvas_theme = CanvasTheme::Light;
    let theme = app.theme();
    app.tab.studio3d = Some(Box::new(studio));
    let mut capture = |tool| {
        app.tab.studio3d.as_mut().unwrap().tool = tool;
        let mut ui = UserInterface::build(
            app.studio3d_body().unwrap(),
            size,
            Cache::new(),
            &mut renderer,
        );
        ui.draw(
            &mut renderer,
            &theme,
            &Style {
                text_color: theme.palette().text,
            },
            mouse::Cursor::Unavailable,
        );
        Headless::screenshot(
            &mut renderer,
            Size::new(W as u32, H as u32),
            1.,
            Color::WHITE,
        )
    };
    let selected = capture(Tool::Move);
    let measured = capture(Tool::Measure);

    // Find the oxygen spheres in the actual Studio viewport, away from
    // the toolbar, axes and status bar. Sample a strip to the left of the
    // distance label, where the dashes must cross opaque red pixels.
    let mut lo = [W, H];
    let mut hi = [0, 0];
    for y in H / 4..3 * H / 4 {
        for x in W / 4..3 * W / 4 {
            let i = (y * W + x) * 4;
            if selected[i].saturating_sub(selected[i + 2]) > 55 {
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x), hi[1].max(y)];
            }
        }
    }
    assert!(hi[0] > lo[0] + 80 && hi[1] > lo[1] + 40);
    let [cx, cy] = [usize::midpoint(lo[0], hi[0]), usize::midpoint(lo[1], hi[1])];
    // Selection halos belong behind the atom. In particular, two selected
    // atoms must not tint the overlap with two blue fills.
    let inside = ((cy + 16) * W + cx - 24) * 4;
    assert!(selected[inside].saturating_sub(selected[inside + 2]) > 100);
    let mut visible = 0;
    for y in cy - 3..=cy + 3 {
        for x in cx - 40..cx - 8 {
            let i = (y * W + x) * 4;
            if selected[i] > selected[i + 2] && measured[i + 2] > measured[i] {
                visible += 1;
            }
        }
    }
    assert!(
        visible >= 8,
        "{backend} showed only {visible} measurement pixels over oxygen"
    );
}
