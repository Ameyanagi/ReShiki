//! Clip analytic ligand surfaces to the sampling sphere and to the opaque
//! molecular model. All positions are in rotated, camera-relative Å.
use crate::{Ligand, dot3, solid::Coverage};
use iced_core::Rectangle;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use reshiki_model::models3d::surface::visible::Occluder;

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

/// The probe's projected bounds are independent of pan and zoom.
pub struct Probe {
    pub center: [f64; 3],
    pub radius: f64,
    pub plane: Rectangle,
    /// Inverse camera distance, or zero for orthographic projection.
    pub inv_camera: f64,
    pub dark: bool,
}

/// Either clip the molecular volumes or paint the angular coverage on
/// the outward-facing surface. Both use the model's actual depth buffer.
pub enum Contents<'a> {
    Volume(&'a mut (dyn Iterator<Item = Ligand> + Send)),
    Shadow(&'a Coverage),
}

impl Probe {
    /// Rasterize the sphere while the UI thread paints the opaque model.
    /// Both use the same pose. The caller can then composite the result
    /// immediately, with no queued frames or reduced-resolution preview.
    pub fn render_while(
        &self,
        resolution: u32,
        contents: Contents<'_>,
        solids: &[Occluder],
        paint_model: impl FnOnce(),
    ) -> (image::RgbaImage, DepthImage) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut result = None;
            rayon::in_place_scope(|scope| {
                scope.spawn(|_| result = Some(self.render(resolution, contents, solids)));
                paint_model();
            });
            result.expect("the scoped surface draw has finished")
        }
        #[cfg(target_arch = "wasm32")]
        {
            paint_model();
            self.render(resolution, contents, solids)
        }
    }

    // Keep the pixel loop in this optimized crate even in a dev build.
    fn render(
        &self,
        resolution: u32,
        contents: Contents<'_>,
        solids: &[Occluder],
    ) -> (image::RgbaImage, DepthImage) {
        let Self {
            center,
            radius,
            plane,
            inv_camera,
            dark,
        } = *self;
        let scale = resolution as f32 / plane.width.max(plane.height);
        let width = (plane.width * scale).ceil() as u32;
        let height = (plane.height * scale).ceil() as u32;
        let depth = model_depth(plane, width, height, solids);
        let (mut spheres, shadow): (Vec<_>, _) = match contents {
            Contents::Volume(ligands) => (
                ligands.map(|(c, r2)| (c, r2, c[2] + r2.sqrt())).collect(),
                None,
            ),
            Contents::Shadow(coverage) => (Vec::new(), Some(coverage)),
        };
        spheres.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
        let mut texture = image::RgbaImage::new(width, height);
        let stride = width as usize * 4;
        let x: Vec<_> = (0..width)
            .map(|i| f64::from(plane.x + (i as f32 + 0.5) * plane.width / width as f32))
            .collect();

        // Each scan line is a plane in camera space. Reject a sphere once
        // per line if its distance to that plane exceeds its radius, keeping
        // the front-to-back order for early termination on the other rays.
        let draw_rows = |start: usize, rows: &mut [u8]| {
            let mut active = Vec::with_capacity(spheres.len());
            for (row, pixels) in rows.chunks_exact_mut(stride).enumerate() {
                let j = start + row;
                let v = f64::from(-plane.y - (j as f32 + 0.5) * plane.height / height as f32);
                let slope = v * inv_camera;
                active.clear();
                active.extend(spheres.iter().copied().filter(|&([_, y, z], r2, _)| {
                    let offset = y - v + z * slope;
                    offset * offset <= r2 * (1. + slope * slope)
                }));
                let depths = &depth.as_raw()[j * width as usize..];
                for ((&u, &z), out) in x.iter().zip(depths).zip(pixels.as_chunks_mut::<4>().0) {
                    let z = f64::from(z);
                    let opaque = if z.is_finite() {
                        z / (1. + z * inv_camera)
                    } else {
                        f64::NEG_INFINITY
                    };
                    *out = Ray::new(u, v, inv_camera)
                        .sample(
                            (center, radius),
                            &active,
                            shadow,
                            dark,
                            f64::from(scale),
                            opaque,
                        )
                        .0;
                }
            }
        };

        // Each group writes independent rows of the full-resolution image.
        #[cfg(not(target_arch = "wasm32"))]
        if resolution >= 256 {
            const ROWS: usize = 16;
            texture
                .as_mut()
                .par_chunks_mut(ROWS * stride)
                .enumerate()
                .for_each(|(i, rows)| draw_rows(i * ROWS, rows));
            return (texture, depth);
        }
        draw_rows(0, texture.as_mut());
        (texture, depth)
    }
}

pub type DepthImage = image::ImageBuffer<image::Luma<f32>, Vec<f32>>;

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
        (center, r): ([f64; 3], f64),
        spheres: &[([f64; 3], f64, f64)],
        shadow: Option<&Coverage>,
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
        let normal = scale3(
            sub3(add3(self.origin, scale3(self.direction, front)), center),
            1. / r,
        );
        let mut surface = None;
        if shadow.is_some_and(|coverage| coverage.covered(normal)) {
            nearest = front;
            surface = Some((center, r));
        }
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
    use iced_core::{Point, Size};
    #[test]
    fn row_culling_matches_all_rays_for_off_center_and_partial_bands() {
        let center = [1.2, -0.7, 0.8];
        let ligands = [
            ([1.1, 1.3, 0.1], 2.25),
            ([-0.6, 0.8, 1.9], 1.8),
            ([2.2, -1.6, -0.1], 3.7),
            ([1.5, -2.5, 0.7], 1.4),
            ([2.5, 1.3, 3.3], 2.8),
        ];
        let plane = Rectangle::new(Point::new(-3.2, -3.4), Size::new(9.2, 7.7));
        let mut all: Vec<_> = ligands
            .iter()
            .map(|&(p, r2): &Ligand| (p, r2, p[2] + r2.sqrt()))
            .collect();
        all.sort_unstable_by(|a, b| b.2.total_cmp(&a.2));
        for (inv_camera, size) in [(0., 144), (0.095, 257)] {
            let probe = Probe {
                center,
                radius: 3.5,
                plane,
                inv_camera,
                dark: true,
            };
            let (pixels, _) = probe.render(size, Contents::Volume(&mut ligands.into_iter()), &[]);
            let (w, h) = pixels.dimensions();
            let scale = f64::from(size as f32 / plane.width);
            for (i, j, pixel) in pixels.enumerate_pixels() {
                let u = f64::from(plane.x + (i as f32 + 0.5) * plane.width / w as f32);
                let v = f64::from(-plane.y - (j as f32 + 0.5) * plane.height / h as f32);
                let expected = Ray::new(u, v, inv_camera).sample(
                    (center, 3.5),
                    &all,
                    None,
                    true,
                    scale,
                    f64::NEG_INFINITY,
                );
                assert_eq!(*pixel, expected, "pixel ({i},{j})");
            }
        }
    }

    #[test]
    fn angular_shadow_is_directional_and_respects_opaque_atoms_in_front() {
        use crate::solid::Cap;
        let coverage = Coverage::new(vec![Cap::from_sphere([0., 0., 5.], 1.7).unwrap()]);
        for inv_camera in [0., 0.06] {
            let sample = |x, z| {
                Ray::new(x, 0., inv_camera).sample(
                    ([0.; 3], 3.5),
                    &[],
                    Some(&coverage),
                    true,
                    50.,
                    z,
                )
            };
            let front = sample(0., 0.);
            let gap = sample(2.5, 0.);
            assert!(front[0] > front[2] && front[3] > 0);
            assert!(gap[2] > gap[0] && gap[3] > 0);
            assert_eq!(sample(0., 3.6), image::Rgba([0; 4]));
        }
    }

    #[test]
    fn the_shell_surrounds_the_model_and_never_tints_atoms_in_front() {
        for inv_camera in [0., 0.08] {
            let ray = Ray::new(0., 0., inv_camera);
            let ligand = [([0., 0., 0.], 1., 1.)];
            let sample = |z| ray.sample(([0.; 3], 3.), &ligand, None, true, 50., z);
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
    fn rays_clip_back_facing_ligands_to_the_sphere_in_both_projections() {
        for inv_camera in [0., 0.08] {
            let center = [0.; 3];
            let ray = Ray::new(0., 0., inv_camera);
            let empty = ray.sample((center, 3.), &[], None, true, 50., f64::NEG_INFINITY);
            // Only the nearest, clipped part of a ligand enters the probe.
            for z in [-3.5, 3.5] {
                let pixel = ray.sample(
                    (center, 3.),
                    &[([0., 0., z], 1., z + 1.)],
                    None,
                    true,
                    50.,
                    f64::NEG_INFINITY,
                );
                assert!(pixel[0] > pixel[2] && pixel[3] > empty[3]);
            }
            for z in [-4.1, 4.1] {
                assert_eq!(
                    ray.sample(
                        (center, 3.),
                        &[([0., 0., z], 1., z + 1.)],
                        None,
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
}
