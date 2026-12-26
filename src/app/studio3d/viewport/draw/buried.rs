//! Translucent ligand surfaces clipped to the %Vbur sphere. The overlay
//! never changes the molecular scene, atom picking or exports.
use super::super::ShadedPose;
use super::{
    Color, Frame, Path, Point, Projection, Rectangle, Size, Stroke, add3, canvas, scale3, sub3,
};
use crate::app::studio3d::{analyze::BuriedVolumeResult, structure::dot3};
use iced::widget::image::Handle;
use reshiki::models3d::surface::visible::Occluder;
use std::{
    cell::RefCell,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(in super::super) struct State(RefCell<Option<Surface>>);

struct Surface {
    source: Weak<BuriedVolumeResult>,
    pose: u64,
    arcs: [Vec<(Point, Point)>; 2],
    turning: bool,
    image: Handle,
}

impl State {
    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        volume: &Arc<BuriedVolumeResult>,
        projection: &Projection,
        pose: &ShadedPose,
        dark: bool,
        turning: bool,
    ) {
        let r = volume.sphere_radius_a;
        let camera = projection.camera;
        let center = camera.rotate_vec(sub3(volume.origin, projection.scene.center));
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
            return;
        }
        let source = Arc::downgrade(volume);
        let mut cached = self.0.borrow_mut();
        if cached.as_ref().is_some_and(|s| {
            !source.ptr_eq(&s.source) || s.pose != pose.key || s.turning != turning
        }) {
            *cached = None;
        }
        let surface = cached.get_or_insert_with(|| {
            // Use a smaller texture while orbiting. The full resolution
            // returns on release, even if the final rotation is unchanged.
            let scale = if turning { 144. } else { 512. } / plane.width.max(plane.height);
            let width = (plane.width * scale).ceil() as u32;
            let height = (plane.height * scale).ceil() as u32;
            let inv_camera = projection.camera_distance().map_or(0., f64::recip);
            let mut spheres = volume
                .ligands
                .iter()
                .map(|&(offset, r2)| {
                    let c = add3(center, camera.rotate_vec(offset));
                    (c, r2, c[2] + r2.sqrt())
                })
                .collect::<Vec<_>>();
            spheres.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
            let depth = model_depth(
                plane,
                width,
                height,
                pose.occluders.as_deref().unwrap_or_default(),
            );
            let texture = image::RgbaImage::from_fn(width, height, |i, j| {
                let u = f64::from(plane.x + (i as f32 + 0.5) * plane.width / width as f32);
                let v = f64::from(-plane.y - (j as f32 + 0.5) * plane.height / height as f32);
                // Undo the projection of Z before comparing with a ray hit.
                let z = f64::from(depth.get_pixel(i, j)[0]);
                let opaque = if z.is_finite() {
                    z / (1. + z * inv_camera)
                } else {
                    f64::NEG_INFINITY
                };
                Ray::new(u, v, inv_camera).sample(
                    center,
                    r,
                    &spheres,
                    dark,
                    f64::from(scale),
                    opaque,
                )
            });

            // Solid arcs on the near hemisphere, faint dashes on the far
            // side. An atom outside the sphere can hide both.
            let [east, north, z] = volume.axes.map(|axis| camera.rotate_vec(axis));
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
                    let front = offset[2] >= inv_camera * dot3(offset, p);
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
            Surface {
                source,
                pose: pose.key,
                turning,
                arcs,
                image: Handle::from_rgba(width, height, texture.into_raw()),
            }
        });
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
            frame.stroke(
                &line,
                Stroke::default()
                    .with_width(w)
                    .with_color(Color { a, ..boundary }),
            );
        }
    }
}

type DepthImage = image::ImageBuffer<image::Luma<f32>, Vec<f32>>;

/// Closest point of the opaque model at each texel. Work in the model
/// renderer's projected Å so zooming does not invalidate the surface.
fn model_depth(plane: Rectangle, width: u32, height: u32, solids: &[Occluder]) -> DepthImage {
    let mut image = DepthImage::from_pixel(width, height, image::Luma([f32::NEG_INFINITY]));
    let dx = plane.width / width as f32;
    let dy = plane.height / height as f32;
    // Touch only the texels covered by a primitive's bounds. A large crystal
    // can contain thousands of sites far away from the chosen center.
    let mut raster = |a: [f32; 3], b: [f32; 3], r: f32, depth: &dyn Fn(f32, f32) -> Option<f32>| {
        let x0 = ((a[0].min(b[0]) - r - plane.x) / dx) as u32;
        let x1 = (((a[0].max(b[0]) + r - plane.x) / dx).ceil() as u32).min(width);
        let y0 = ((a[1].min(b[1]) - r - plane.y) / dy) as u32;
        let y1 = (((a[1].max(b[1]) + r - plane.y) / dy).ceil() as u32).min(height);
        for y in y0..y1 {
            let v = plane.y + (y as f32 + 0.5) * dy;
            for x in x0..x1 {
                let u = plane.x + (x as f32 + 0.5) * dx;
                if let Some(z) = depth(u, v) {
                    let image::Luma([old]) = image.get_pixel_mut(x, y);
                    *old = old.max(z);
                }
            }
        }
    };
    for &solid in solids {
        match solid {
            Occluder::Ball {
                center: c,
                radius,
                depth,
            } => {
                raster(c, c, radius, &|x, y| {
                    let d2 = (x - c[0]).powi(2) + (y - c[1]).powi(2);
                    let h = 1. - d2 / (radius * radius);
                    (h >= 0.).then(|| c[2] + depth * h.sqrt())
                });
            }
            Occluder::Stick { a, b, half, depth } => {
                let vx = b[0] - a[0];
                let vy = b[1] - a[1];
                let len2 = vx * vx + vy * vy;
                if len2 == 0. {
                    continue;
                }
                raster(a, b, half[0].max(half[1]), &|x, y| {
                    let (x, y) = (x - a[0], y - a[1]);
                    let t = (x * vx + y * vy) / len2;
                    if !(0.0..=1.).contains(&t) {
                        return None;
                    }
                    let lerp = |p: f32, q: f32| p + (q - p) * t;
                    let radius = lerp(half[0], half[1]);
                    let h = 1. - (x * vy - y * vx).powi(2) / (len2 * radius * radius);
                    (h >= 0.).then(|| lerp(a[2], b[2]) + lerp(depth[0], depth[1]) * h.sqrt())
                });
            }
        }
    }
    image
}

/// Camera-space line through a pixel on the z=0 plane. Increasing z faces
/// the viewer. An orthographic camera has zero inverse distance.
struct Ray {
    origin: [f64; 3],
    direction: [f64; 3],
    inv_len2: f64,
}

impl Ray {
    fn new(x: f64, y: f64, inv_camera: f64) -> Self {
        let direction = [-x * inv_camera, -y * inv_camera, 1.];
        Self {
            origin: [x, y, 0.],
            direction,
            inv_len2: dot3(direction, direction).recip(),
        }
    }

    fn interval(&self, center: [f64; 3], r2: f64) -> Option<(f64, f64)> {
        let offset = sub3(center, self.origin);
        let along = dot3(offset, self.direction);
        let z = along * self.inv_len2;
        let d2 = r2 - dot3(offset, offset) + z * along;
        if d2 <= 0. {
            return None;
        }
        let half = (d2 * self.inv_len2).sqrt();
        Some((z - half, z + half))
    }

    fn sample(
        &self,
        center: [f64; 3],
        r: f64,
        spheres: &[([f64; 3], f64, f64)],
        dark: bool,
        scale: f64,
        opaque: f64,
    ) -> image::Rgba<u8> {
        let Some((back, front)) = self.interval(center, r * r) else {
            return image::Rgba([0; 4]);
        };
        if opaque >= front {
            return image::Rgba([0; 4]);
        }
        // An exposed part of the molecule can be in front of the ligand
        // while still inside the probe. It sees only the glass shell.
        let mut nearest = back.max(opaque);
        let mut surface = None;
        for &(atom, r2, top) in spheres {
            if top <= nearest {
                break;
            }
            if let Some((far, near)) = self.interval(atom, r2)
                && far < front
                && near > nearest
            {
                if near >= front {
                    // A cut through a ligand follows the probe surface exactly.
                    nearest = front;
                    surface = Some((center, r));
                    break;
                }
                nearest = near;
                surface = Some((atom, r2.sqrt()));
            }
        }

        let chord = (front - back) * 0.5;
        let inset = chord * chord * scale / (2. * r);
        let rim = (1.75 - inset).clamp(0., 1.);
        let boundary = if dark {
            [101., 223., 225.]
        } else {
            [13., 104., 127.]
        };
        let (mut rgb, mut alpha) = if let Some((atom, radius)) = surface {
            let hit = add3(self.origin, scale3(self.direction, nearest));
            let n = scale3(sub3(hit, atom), 1. / radius);
            let light = dot3(n, [-0.39, 0.56, 0.73]).max(0.);
            let shine = dot3(n, [-0.21, 0.30, 0.93]).max(0.).powi(24);
            let facing = dot3(n, self.direction).abs().min(1.);
            let edge = (1. - facing).powi(3);
            let glow = if dark { 1. } else { 0.72 };
            let rgb = [
                (225. + 30. * light) * glow,
                (91. + 102. * light + 62. * shine) * glow,
                (27. + 46. * light + 160. * shine) * glow,
            ];
            let coverage = (radius * scale * facing * facing * 0.5).min(1.);
            (
                rgb,
                0.30 + 0.18 * light + 0.45 * edge * coverage + 0.17 * shine,
            )
        } else {
            (boundary, 0.036 + 0.11 * (1. - chord / r).powi(3))
        };
        // Reflect a soft light on the *front* of the glass, including over
        // ligand surfaces. A lighter tint keeps element colors distinguishable.
        let normal = scale3(
            sub3(add3(self.origin, scale3(self.direction, front)), center),
            1. / r,
        );
        let shine = dot3(normal, [-0.47, 0.66, 0.586]).max(0.).powi(38);
        let glass = 0.055 + 0.14 * (1. - normal[2]).clamp(0., 1.).powi(3) + shine * 0.30;
        if opaque > back && surface.is_some() {
            alpha *= 0.60;
        }
        let opacity = glass + alpha * (1. - glass);
        for (c, edge) in rgb.iter_mut().zip(boundary) {
            let tint = edge + (255. - edge) * shine;
            *c = (tint * glass + *c * alpha * (1. - glass)) / opacity;
        }
        alpha = opacity;
        let blend = |a: f64, b: f64| (a * (1. - rim) + b * rim) as u8;
        image::Rgba([
            blend(rgb[0], boundary[0]),
            blend(rgb[1], boundary[1]),
            blend(rgb[2], boundary[2]),
            blend(alpha * 255., 246. * inset.min(1.)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_surrounds_the_model_and_never_tints_atoms_in_front() {
        for inv_camera in [0., 0.08] {
            let ray = Ray::new(0., 0., inv_camera);
            let ligand = [([0., 0., 0.], 1., 1.)];
            let sample = |z| ray.sample([0.; 3], 3., &ligand, true, 50., z);
            // Looking through the ligand at a ball within it.
            let inside = sample(0.4);
            assert!(inside[0] > inside[2] && inside[3] > 0 && inside[3] < 255);
            // A ball inside the probe, but closer than the amber volume.
            let glass = sample(2.);
            assert!(glass[2] > glass[0] && glass[3] > 0);
            assert_eq!(sample(3.1), image::Rgba([0; 4]));
            // The ligand appears in front of a ball beyond the far side.
            assert_eq!(sample(-3.1), sample(f64::NEG_INFINITY));
        }
    }

    #[test]
    fn model_depth_uses_nearest_ball_and_tapered_bond_without_filling_gaps() {
        // One projected Å per texel, with (0,0) at pixel (5,5).
        let plane = Rectangle::new(Point::new(-5.5, -5.5), Size::new(11., 11.));
        let mut solids = [
            Occluder::Ball {
                center: [0., 0., 0.],
                radius: 2.,
                depth: 2.,
            },
            Occluder::Stick {
                a: [-4., 0., 0.],
                b: [4., 0., 2.],
                half: [0.5, 1.5],
                depth: [0.5, 1.],
            },
            Occluder::Ball {
                center: [3., 0., 3.],
                radius: 0.5,
                depth: 0.5,
            },
        ];
        let image = model_depth(plane, 11, 11, &solids);
        solids.reverse();
        assert_eq!(image, model_depth(plane, 11, 11, &solids));
        assert_eq!(image.get_pixel(5, 5)[0], 2.);
        assert_eq!(image.get_pixel(8, 5)[0], 3.5);
        assert!((image.get_pixel(2, 5)[0] - 0.8125).abs() < 1e-5);
        assert_eq!(image.get_pixel(2, 6)[0], f32::NEG_INFINITY);
        assert!(image.get_pixel(8, 6)[0] > 1.75);
        assert_eq!(image.get_pixel(10, 5)[0], f32::NEG_INFINITY);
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

    #[test]
    fn rays_clip_back_facing_ligands_to_the_sphere_in_both_projections() {
        for inv_camera in [0., 0.08] {
            let center = [0.; 3];
            let ray = Ray::new(0., 0., inv_camera);
            let empty = ray.sample(center, 3., &[], true, 50., f64::NEG_INFINITY);
            // Only the nearest, clipped part of a ligand enters the probe.
            for z in [-3.5, 3.5] {
                let pixel = ray.sample(
                    center,
                    3.,
                    &[([0., 0., z], 1., z + 1.)],
                    true,
                    50.,
                    f64::NEG_INFINITY,
                );
                assert!(pixel[0] > pixel[2] && pixel[3] > empty[3]);
            }
            for z in [-4.1, 4.1] {
                assert_eq!(
                    ray.sample(
                        center,
                        3.,
                        &[([0., 0., z], 1., z + 1.)],
                        true,
                        50.,
                        f64::NEG_INFINITY
                    ),
                    empty
                );
            }
            assert!(Ray::new(4., 0., inv_camera).interval(center, 9.).is_none());
            let z = 2.;
            let p = 1. / (1. - z * inv_camera);
            let off_axis = Ray::new(p, -p, inv_camera);
            let (a, b) = off_axis.interval([1., -1., z], 0.01).unwrap();
            assert!(a < z && z < b);
        }
    }

    #[tokio::test]
    #[ignore = "Opt-in Studio volume cache regression"]
    async fn buried_surface_reuses_pan_and_zoom_but_tracks_pose_and_quality() {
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
            state.draw(
                &mut frame,
                vp.buried_volume.as_ref().unwrap(),
                &projection,
                &vp.shaded_pose(&viewport, &projection.scene).unwrap(),
                false,
                turning,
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
        assert_ne!(still, moving);
        assert_eq!(still, render(&studio, false));
        studio.camera.perspective = 0.;
        let ortho = render(&studio, false);
        assert_ne!(still, ortho);
        studio.buried_include_h = false;
        assert_ne!(ortho, render(&studio, false));
    }
}
