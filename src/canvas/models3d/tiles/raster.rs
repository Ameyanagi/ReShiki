//! Paint the common model shapes with resvg's rasterizer, bypassing SVG
//! serialization and parsing. Keep paint order in sync with scene/svg.rs.
use super::World;
use reshiki::scene::{self, Outline, Primitive};
use resvg::tiny_skia::{
    Color, FillRule, GradientStop, IntRect, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, PixmapMut, PixmapPaint, Point, RadialGradient, Rect, SpreadMode, Stroke,
    StrokeDash, Transform,
};

fn stops(colors: &[(f32, [u8; 3])]) -> Vec<GradientStop> {
    colors
        .iter()
        .map(|&(at, [r, g, b])| GradientStop::new(at, Color::from_rgba8(r, g, b, 255)))
        .collect()
}

fn stroke(
    pixmap: &mut PixmapMut<'_>,
    path: &Path,
    outline: Outline,
    cap: LineCap,
    dash: f32,
    transform: Transform,
) {
    let [r, g, b] = outline.color;
    let mut ink = Paint::default();
    ink.set_color_rgba8(r, g, b, (outline.alpha * 255.).round() as u8);
    let style = Stroke {
        width: outline.width,
        line_cap: cap,
        line_join: LineJoin::Round,
        dash: if dash > 0. {
            StrokeDash::new(vec![dash, dash], 0.)
        } else {
            None
        },
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &ink, &style, transform, None);
}

fn lines<'a>(path: &mut PathBuilder, points: impl IntoIterator<Item = &'a World>) {
    let mut points = points.into_iter();
    if let Some(p) = points.next() {
        path.move_to(p.x, p.y);
        for p in points {
            path.line_to(p.x, p.y);
        }
    }
}

fn bond<'a>(
    pixmap: &mut PixmapMut<'_>,
    points: impl IntoIterator<Item = &'a World>,
    from: World,
    to: World,
    colors: &[(f32, [u8; 3])],
    transform: Transform,
) -> bool {
    let Some(shader) = LinearGradient::new(
        Point::from_xy(from.x, from.y),
        Point::from_xy(to.x, to.y),
        stops(colors),
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return false;
    };
    let mut body = PathBuilder::new();
    lines(&mut body, points);
    body.close();
    if let Some(path) = body.finish() {
        let fill = Paint {
            shader,
            ..Paint::default()
        };
        pixmap.fill_path(&path, &fill, FillRule::Winding, transform, None);
    }
    true
}

/// Keep the visible rim circular at any zoom. As in ring_data, long chords
/// and points off the rim follow the cut through the sphere.
fn ring(path: &mut PathBuilder, points: &[World], center: World, radius: f32, closed: bool) {
    let Some((&first, rest)) = points.split_first() else {
        return;
    };
    path.move_to(first.x, first.y);
    let rim = |p: World| (p.distance(center) - radius).abs() <= radius * 2e-3;
    let mut a = first;
    for b in rest.iter().copied().chain(closed.then_some(first)) {
        let chord = a.distance(b);
        if chord < radius * 0.8 && rim(a) && rim(b) {
            // Cubic arc with tangent length 4r/3 tan(angle/4).
            let (ax, ay) = (a.x - center.x, a.y - center.y);
            let (bx, by) = (b.x - center.x, b.y - center.y);
            let half = chord / (2. * radius);
            let k = (4. / 3. * half / (1. + (1. - half * half).sqrt())).copysign(ax * by - ay * bx);
            path.cubic_to(
                a.x - k * ay,
                a.y + k * ax,
                b.x + k * by,
                b.y - k * bx,
                b.x,
                b.y,
            );
        } else {
            path.line_to(b.x, b.y);
        }
        a = b;
    }
    if closed {
        path.close();
    }
}

/// On failure the caller discards any painted prefix and renders the run as SVG.
pub(super) fn paint(pixmap: &mut Pixmap, run: &[Primitive], transform: Transform) -> bool {
    // Bounding boxes from scene::bounds include the page margin for SVG
    // export. Keep only outline clearance around each transparent layer.
    let inset = reshiki::style::DEFAULT.world(4.) - 1.;
    let shapes = run
        .iter()
        .filter_map(|primitive| {
            let (lo, hi) = scene::bounds(std::slice::from_ref(primitive));
            let rect = Rect::from_ltrb(lo.x + inset, lo.y + inset, hi.x - inset, hi.y - inset)?
                .transform(transform)?
                .round_out()?;
            Some((primitive, rect))
        })
        .collect::<Vec<_>>();
    let w = pixmap.width();
    let band = |data: &mut [u8], y: u32| {
        let height = data.len() as u32 / (4 * w);
        let Some(mut pixels) = PixmapMut::from_bytes(data, w, height) else {
            return false;
        };
        let Some(area) = IntRect::from_xywh(0, y as i32, w, height) else {
            return false;
        };
        let matrix = transform.post_translate(0., -(y as f32));
        for &(shape, bounds) in &shapes {
            let Some(rect) = bounds.intersect(&area) else {
                continue;
            };
            if let Primitive::Opacity { alpha, primitive } = shape {
                let Some(mut layer) = Pixmap::new(rect.width(), rect.height()) else {
                    return false;
                };
                let (x, top) = (rect.x(), rect.y());
                let local = transform.post_translate(-(x as f32), -(top as f32));
                if !paint_shape(&mut layer.as_mut(), primitive, local) {
                    return false;
                }
                pixels.draw_pixmap(
                    x,
                    top - y as i32,
                    layer.as_ref(),
                    &PixmapPaint {
                        opacity: *alpha,
                        ..PixmapPaint::default()
                    },
                    Transform::identity(),
                    None,
                );
            } else if !paint_shape(&mut pixels, shape, matrix) {
                return false;
            }
        }
        true
    };
    // Disjoint scan lines can be painted independently without changing
    // depth order. Small previews don't need worker threads.
    #[cfg(not(target_arch = "wasm32"))]
    if pixmap.height() >= 512 && shapes.len() >= 64 {
        let rows = pixmap.height().div_ceil(6);
        return std::thread::scope(|scope| {
            let jobs = pixmap
                .data_mut()
                .chunks_mut((rows * w * 4) as usize)
                .enumerate()
                .map(|(i, chunk)| scope.spawn(move || band(chunk, i as u32 * rows)))
                .collect::<Vec<_>>();
            jobs.into_iter().all(|job| job.join().unwrap_or(false))
        });
    }
    band(pixmap.data_mut(), 0)
}

fn paint_shape(pixmap: &mut PixmapMut<'_>, primitive: &Primitive, transform: Transform) -> bool {
    let point = |p: &World| Point::from_xy(p.x, p.y);
    match primitive {
        Primitive::Sphere {
            center,
            radius,
            focal,
            stops: colors,
            outline,
            contact,
        } => {
            let Some(shader) = RadialGradient::new(
                point(focal),
                point(center),
                *radius,
                stops(colors),
                SpreadMode::Pad,
                Transform::identity(),
            ) else {
                return false;
            };
            let fill = Paint {
                shader,
                ..Paint::default()
            };
            if let Some(contact) = contact {
                let mut region = PathBuilder::new();
                for contour in &contact.region {
                    ring(&mut region, contour, *center, *radius, true);
                }
                if let Some(path) = region.finish() {
                    pixmap.fill_path(&path, &fill, FillRule::EvenOdd, transform, None);
                }
                if let Some(outline) = outline {
                    let mut edges = PathBuilder::new();
                    for rim in &contact.rim {
                        ring(&mut edges, rim, *center, *radius, false);
                    }
                    for seam in &contact.seams {
                        lines(&mut edges, seam);
                    }
                    if let Some(path) = edges.finish() {
                        stroke(pixmap, &path, *outline, LineCap::Round, 0., transform);
                    }
                }
            } else {
                // Four cubic quarter arcs, as used for circles by usvg.
                let World { x, y } = *center;
                let r = *radius;
                let k = 0.552_284_8 * r;
                let mut circle = PathBuilder::with_capacity(6, 13);
                circle.move_to(x + r, y);
                circle.cubic_to(x + r, y + k, x + k, y + r, x, y + r);
                circle.cubic_to(x - k, y + r, x - r, y + k, x - r, y);
                circle.cubic_to(x - r, y - k, x - k, y - r, x, y - r);
                circle.cubic_to(x + k, y - r, x + r, y - k, x + r, y);
                circle.close();
                let Some(path) = circle.finish() else {
                    return false;
                };
                pixmap.fill_path(&path, &fill, FillRule::Winding, transform, None);
                if let Some(outline) = outline {
                    stroke(pixmap, &path, *outline, LineCap::Butt, 0., transform);
                }
            }
        }
        Primitive::ShadedQuad {
            corners,
            cap,
            from,
            to,
            stops,
            outline,
        } => {
            if !bond(
                pixmap,
                corners.iter().chain(cap),
                *from,
                *to,
                stops,
                transform,
            ) {
                return false;
            }
            if let Some(outline) = outline {
                let [a, b, c, d] = corners;
                let mut edges = PathBuilder::new();
                if cap.is_empty() {
                    lines(&mut edges, [a, b]);
                    lines(&mut edges, [d, c]);
                } else {
                    lines(&mut edges, [c, d].into_iter().chain(cap).chain([a, b]));
                }
                if let Some(path) = edges.finish() {
                    stroke(pixmap, &path, *outline, LineCap::Butt, 0., transform);
                }
            }
        }
        Primitive::ShadedPolygon {
            points,
            from,
            to,
            stops,
            outline,
        } => {
            // Stick sides are half hidden beneath their fill.
            if let (Some(outline), [a, b, .., c, d]) = (outline, points.as_slice()) {
                let mut edges = PathBuilder::new();
                lines(&mut edges, [b, a]);
                lines(&mut edges, [c, d]);
                if let Some(path) = edges.finish() {
                    stroke(pixmap, &path, *outline, LineCap::Butt, 0., transform);
                }
            }
            if !bond(pixmap, points, *from, *to, stops, transform) {
                return false;
            }
        }
        Primitive::Contour { polygons, outline } => {
            let mut edges = PathBuilder::new();
            for polygon in polygons {
                lines(&mut edges, polygon);
                edges.close();
            }
            if let Some(path) = edges.finish() {
                stroke(pixmap, &path, *outline, LineCap::Butt, 0., transform);
            }
        }
        Primitive::Wire {
            from,
            to,
            width,
            color,
            dash,
        } => {
            let mut wire = PathBuilder::new();
            lines(&mut wire, [from, to]);
            let cap = if *dash > 0. {
                LineCap::Butt
            } else {
                LineCap::Round
            };
            if let Some(path) = wire.finish() {
                stroke(
                    pixmap,
                    &path,
                    Outline {
                        width: *width,
                        color: *color,
                        alpha: 1.,
                    },
                    cap,
                    *dash,
                    transform,
                );
            }
        }
        _ => return false,
    }
    true
}
