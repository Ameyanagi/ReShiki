//! Clipped buried volume or angular shadows on a sphere. The overlay
//! never changes the molecular scene, atom picking or exports.
use super::super::ShadedPose;
use super::{
    Color, Frame, Path, Point, Projection, Rectangle, Size, Stroke, add3, canvas, scale3, sub3,
};
use crate::app::studio3d::{
    analyze::BuriedVolumeResult,
    solid::{DISPLAY_RADIUS, SolidAngle},
    structure::dot3,
};
use iced::widget::image::Handle;
use reshiki_buried_volume::surface::{Contents, Probe};
use std::{
    cell::RefCell,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(in super::super) struct State(RefCell<Option<Surface>>);

pub(super) enum Overlay<'a> {
    Volume(&'a Arc<BuriedVolumeResult>),
    Shadow(&'a Arc<SolidAngle>),
}

struct Surface {
    // The weak key only identifies the cached analysis. Do not retain
    // its grid or shadows after Studio replaces the result.
    source: Weak<dyn std::any::Any>,
    pose: u64,
    arcs: [Vec<(Point, Point)>; 2],
    image: Handle,
}

impl State {
    pub(super) fn draw(
        &self,
        [frame, guides]: [&mut Frame; 2],
        overlay: Overlay<'_>,
        projection: &Projection,
        pose: &ShadedPose,
        dark: bool,
        draw_model: impl FnOnce(&mut Frame),
    ) {
        let (point, r, axes) = match overlay {
            Overlay::Volume(v) => (v.origin, v.sphere_radius_a, v.axes),
            Overlay::Shadow(s) => (s.origin, DISPLAY_RADIUS, s.axes),
        };
        let camera = projection.camera;
        let center = camera.rotate_vec(sub3(point, projection.scene.center));
        let origin = projection.project_world(projection.scene.center).0;
        let px = projection.pixels_per_angstrom(0.) as f32;

        // Work in projected Å so a pan, zoom, or resize reuses the image.
        // Both depth extremes matter for a site away from the optical axis.
        let [x, y, z] = center;
        let [near, far] = [z + r, z - r].map(|depth| {
            let f = projection.perspective_factor(depth);
            let corner = Point::new(((x - r) * f) as f32, (-(y + r) * f) as f32);
            let side = (2. * r * f) as f32;
            Rectangle::new(corner, Size::new(side, side))
        });
        let plane = near.union(&far);
        let rect = Rectangle {
            x: origin.x + plane.x * px,
            y: origin.y + plane.y * px,
            width: plane.width * px,
            height: plane.height * px,
        };
        if !rect.intersects(&Rectangle::with_size(frame.size())) {
            return draw_model(frame);
        }
        let source: Weak<dyn std::any::Any> = match overlay {
            Overlay::Volume(v) => Arc::<BuriedVolumeResult>::downgrade(v),
            Overlay::Shadow(s) => Arc::<SolidAngle>::downgrade(s),
        };
        let mut cached = self.0.borrow_mut();
        let surface = if let Some(surface) = cached
            .as_ref()
            .filter(|s| source.ptr_eq(&s.source) && s.pose == pose.key)
        {
            draw_model(frame);
            surface
        } else {
            // The last drag frame is also the resting frame. Retain its
            // texture across release, just as for a pan or a zoom.
            let probe = Probe {
                center,
                radius: r,
                plane,
                inv_camera: projection.camera_distance().map_or(0., f64::recip),
                dark,
            };
            let mut ligands;
            let shadow;
            let contents = match overlay {
                Overlay::Volume(v) => {
                    ligands = v
                        .ligands
                        .iter()
                        .map(|&(offset, r2)| (add3(center, camera.rotate_vec(offset)), r2));
                    Contents::Volume(&mut ligands)
                }
                Overlay::Shadow(s) => {
                    shadow = s.coverage.rotated(|normal| camera.rotate_vec(normal));
                    Contents::Shadow(&shadow)
                }
            };
            let (texture, depth) = probe.render_while(
                512,
                contents,
                pose.occluders.as_deref().unwrap_or_default(),
                || draw_model(frame),
            );
            let (width, height) = texture.dimensions();

            // Solid arcs on the near hemisphere, faint dashes on the far
            // side. An atom outside the sphere can hide both.
            let [east, north, z] = axes.map(|axis| camera.rotate_vec(axis));
            let mut arcs: [Vec<(Point, Point)>; 2] = Default::default();
            for (u, v) in [(east, z), (north, z), (east, north)] {
                let mut previous = None;
                for i in 0..=256 {
                    let (s, c) = (std::f64::consts::TAU * f64::from(i) / 256.).sin_cos();
                    let offset = add3(scale3(u, c * r), scale3(v, s * r));
                    let p = add3(center, offset);
                    let f = projection.perspective_factor(p[2]);
                    let point = Point::new((p[0] * f) as f32, (-p[1] * f) as f32);
                    let x = ((point.x - plane.x) * width as f32 / plane.width) as u32;
                    let y = ((point.y - plane.y) * height as f32 / plane.height) as u32;
                    if depth
                        .get_pixel_checked(x, y)
                        .is_some_and(|d| f64::from(d[0]) > p[2] * f)
                    {
                        previous = None;
                        continue;
                    }
                    let front = offset[2] >= probe.inv_camera * dot3(offset, p);
                    if let Some(last) = previous {
                        if front {
                            arcs[1].push((last, point));
                        } else if i % 4 < 2 {
                            arcs[0].push((last, point));
                        }
                    }
                    previous = Some(point);
                }
            }
            cached.insert(Surface {
                source,
                pose: pose.key,
                arcs,
                image: Handle::from_rgba(width, height, texture.into_raw()),
            })
        };
        frame.draw_image(rect, canvas::Image::new(surface.image.clone()));

        let boundary = if dark {
            Color::from_rgb8(134, 237, 237)
        } else {
            Color::from_rgb8(13, 109, 131)
        };
        let screen = |p: Point| Point::new(origin.x + p.x * px, origin.y + p.y * px);
        for (parts, (a, w)) in surface.arcs.iter().zip([(0.27, 1.), (0.68, 1.25)]) {
            let line = Path::new(|path| {
                let mut last = None;
                for &(p, q) in parts {
                    if last != Some(p) {
                        path.move_to(screen(p));
                    }
                    path.line_to(screen(q));
                    last = Some(q);
                }
            });
            guides.stroke(
                &line,
                Stroke::default()
                    .with_width(w)
                    .with_color(Color { a, ..boundary }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use reshiki::models3d::surface::visible::Occluder;

    #[tokio::test]
    async fn buried_volume_drag_and_release_are_pixel_identical() {
        use crate::app::studio3d::{
            Action, InspectorPage, Preset, Structure, Studio, handle_studio_local_action as act,
            view,
            viewport::{DragMode, ViewportState},
        };
        use iced::{
            Renderer, Theme,
            advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless},
        };

        let mut renderer =
            <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
                .await
                .unwrap();
        let bounds = Rectangle::with_size(Size::new(360., 300.));
        let mut capture = |studio: &Studio, state: &ViewportState| {
            let vp = view::viewport(studio, Default::default(), Default::default());
            assert!(vp.buried_volume.is_some());
            renderer.reset(bounds);
            for layer in vp.draw_frame(state, &renderer, &Theme::Dark, bounds) {
                renderer.draw_geometry(layer);
            }
            Headless::screenshot(&mut renderer, Size::new(720, 600), 2., Color::BLACK)
        };
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.page = InspectorPage::Analyze;
        studio.show_buried_volume = true;
        let mut state = ViewportState::default();
        let initial = capture(&studio, &state);
        state.drag = Some(DragMode::Orbit);
        state.moved = true;
        studio.camera.rotation = reshiki::models3d::turn(studio.camera.rotation, 30., -25., false);
        let moving = capture(&studio, &state);
        assert!(initial != moving);
        state.drag = None;
        let released = capture(&studio, &state);
        act(&mut studio, Action::SlideBuriedRadius(4.1));
        let sliding = capture(&studio, &state);
        assert!(sliding != released);
        act(&mut studio, Action::EndSliderDrag);
        let settled = capture(&studio, &state);
        let changed = |a: &[u8], b: &[u8]| {
            a.as_chunks::<4>()
                .0
                .iter()
                .zip(b.as_chunks::<4>().0)
                .filter(|(x, y)| x != y)
                .count()
        };
        assert_eq!(
            [changed(&moving, &released), changed(&sliding, &settled)],
            [0, 0],
            "pixels changed on orbit and radius release"
        );
    }

    #[test]
    fn buried_volume_keeps_the_same_model_detail_on_repeated_crystals_during_orbit() {
        use crate::app::studio3d::{
            InspectorPage, Preset, Structure, Studio, view,
            viewport::{DragMode, ViewportState},
        };
        let mut studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [4; 3]);
        studio.page = InspectorPage::Analyze;
        studio.show_buried_volume = true;
        let mut state = ViewportState::default();
        let detail = |s: &Studio, state: &ViewportState| {
            let vp = view::viewport(s, Default::default(), Default::default());
            let scene = vp.ensure_scene(state, false).unwrap();
            vp.shaded_pose(state, &scene).unwrap().image.oversample()
        };
        state.drag = Some(DragMode::Orbit);
        assert_eq!(detail(&studio, &state), 2.);
        state.moved = true;
        assert_eq!(detail(&studio, &state), 2.);
        state.drag = None;
        assert_eq!(detail(&studio, &state), 2.);
        state.drag = Some(DragMode::Orbit);
        studio.show_buried_volume = false;
        assert_eq!(detail(&studio, &state), 1.);
    }

    #[test]
    fn toggling_volume_reuses_the_model_pose_and_follows_the_shown_bond_rails() {
        use crate::app::studio3d::{
            InspectorPage, Preset, Structure, Studio, view, viewport::ViewportState,
        };
        let state = ViewportState::default();
        let mut s = Structure::preset(Preset::Ethanol);
        s.bonds[0].order = 2;
        let mut studio = Studio::new(None, s, None, None, [1; 3]);
        studio.page = InspectorPage::Analyze;
        let pose = |s: &Studio| {
            let vp = view::viewport(s, Default::default(), Default::default());
            let scene = vp.ensure_scene(&state, false).unwrap();
            vp.shaded_pose(&state, &scene).unwrap()
        };
        let original = pose(&studio);
        assert!(original.occluders.is_none());
        studio.show_buried_volume = true;
        let overlay = pose(&studio);
        assert_eq!(original.key, overlay.key);
        let solids = overlay.occluders.unwrap();
        assert_eq!(
            solids
                .iter()
                .filter(|p| matches!(p, Occluder::Ball { .. }))
                .count(),
            9
        );
        assert_eq!(
            solids
                .iter()
                .filter(|p| matches!(p, Occluder::Stick { .. }))
                .count(),
            18
        );
        assert!(Arc::ptr_eq(&solids, &pose(&studio).occluders.unwrap()));
        studio.show_hydrogens = false;
        studio.show_bond_orders = false;
        let hidden = pose(&studio).occluders.unwrap();
        assert_eq!(
            hidden
                .iter()
                .filter(|p| matches!(p, Occluder::Ball { .. }))
                .count(),
            3
        );
        assert_eq!(
            hidden
                .iter()
                .filter(|p| matches!(p, Occluder::Stick { .. }))
                .count(),
            4
        );
    }

    #[tokio::test]
    #[ignore = "Opt-in Studio volume cache regression"]
    async fn buried_surface_reuses_pan_zoom_and_release_but_tracks_pose_and_inputs() {
        use crate::app::studio3d::{
            InspectorPage, Preset, Structure, Studio, view, viewport::ViewportState,
        };
        use iced::{Renderer, advanced::renderer::Headless};
        let size = Size::new(684., 580.);
        let renderer =
            <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
                .await
                .unwrap();
        let viewport = ViewportState::default();
        let state = State::default();
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.page = InspectorPage::Analyze;
        studio.show_buried_volume = true;
        let render = |s: &Studio, turning| {
            let vp = view::viewport(s, Default::default(), Default::default());
            let projection = vp
                .projection(&viewport, Rectangle::with_size(size), turning)
                .unwrap();
            let mut frame = Frame::new(&renderer, size);
            let mut guides = Frame::new(&renderer, size);
            state.draw(
                [&mut frame, &mut guides],
                Overlay::Volume(vp.buried_volume.as_ref().unwrap()),
                &projection,
                &vp.shaded_pose(&viewport, &projection.scene).unwrap(),
                false,
                |_| {},
            );
            state.0.borrow().as_ref().unwrap().image.id()
        };
        let start = render(&studio, false);
        studio.camera.pan = [45., 30.];
        studio.camera.zoom = 1.3;
        assert_eq!(start, render(&studio, false));
        studio.camera.look_along_direction([0., 1., 0.]);
        let moving = render(&studio, true);
        assert_ne!(start, moving);
        let still = render(&studio, false);
        assert_eq!(still, moving);
        assert_eq!(still, render(&studio, false));
        studio.camera.perspective = 0.;
        let ortho = render(&studio, false);
        assert_ne!(still, ortho);
        studio.buried_include_h = false;
        assert_ne!(ortho, render(&studio, false));
    }
}
