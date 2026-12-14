//! Paint the common model shapes with resvg's rasterizer, bypassing SVG
//! serialization and parsing. Keep paint order in sync with scene/svg.rs.
use super::World;
use reshiki::scene::{self, Outline, Primitive};
use resvg::tiny_skia::{
    Color, FillRule, GradientStop, IntRect, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, PixmapMut, PixmapRef, Point, RadialGradient, Rect, SpreadMode, Stroke,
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

#[derive(Clone, Copy)]
pub(super) enum Blend {
    Over(f32),
    DestinationOut,
}

/// Integer-aligned premultiplied pixels. Skip empty parts of bond and glyph
/// bounds. Use tiny-skia's high precision pipeline order and nearest-even
/// rounding so a turn has the same edge pixels as a stationary image.
pub(super) fn composite(
    pixels: &mut PixmapMut<'_>,
    x: usize,
    y: usize,
    layer: PixmapRef<'_>,
    blend: Blend,
) {
    let stride = pixels.width() as usize;
    let target = pixels
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .chunks_exact_mut(stride)
        .skip(y);
    let source = layer
        .data()
        .as_chunks::<4>()
        .0
        .chunks_exact(layer.width() as usize);
    let (alpha, color) = match blend {
        Blend::Over(opacity) => (opacity, opacity),
        Blend::DestinationOut => (1., 0.),
    };
    const UNIT: f32 = 1. / 255.;
    for (dst, src) in target.zip(source) {
        for (to, from) in dst.iter_mut().skip(x).zip(src) {
            let [_, _, _, coverage] = *from;
            if coverage == 0 {
                continue;
            }
            let inverse = 1. - f32::from(coverage) * UNIT * alpha;
            for (d, s) in to.iter_mut().zip(from) {
                let out = f32::from(*d) * UNIT * inverse + f32::from(*s) * UNIT * color;
                *d = (out * 255.).round_ties_even() as u8;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
const BANDS: u32 = 6;

/// In a slab, thousands of translucent copies can all lie in one or two
/// scanline bands. Paint the isolated layers independently, then composite
/// them in the original depth order. Keep small runs and very large layers
/// on the one-layer-at-a-time path.
#[cfg(not(target_arch = "wasm32"))]
fn prepare_layers(
    shapes: &[(&Primitive, IntRect)],
    transform: Transform,
    width: u32,
    height: u32,
    rows: u32,
) -> Option<Vec<(u32, Pixmap)>> {
    const MIN_LAYERS: usize = 128;
    const BUDGET: u64 = 24 * 1024 * 1024;
    // Each clipped layer also has an entry in the work list, a pixmap and
    // an allocation. Cap the number of small pieces as well as pixel storage.
    const PIECE_OVERHEAD: u64 = 128;
    if shapes
        .iter()
        .filter(|(p, _)| matches!(p, Primitive::Opacity { .. }))
        .take(MIN_LAYERS)
        .count()
        < MIN_LAYERS
    {
        return Some(Vec::new());
    }
    // Keep exactly the same band clips as the sequential layers. A different
    // clip can shift antialiased edges at the boundary.
    let mut pieces = Vec::new();
    let mut bytes = 0;
    for y in (0..height).step_by(rows as usize) {
        let area = IntRect::from_xywh(0, y as i32, width, rows.min(height - y))?;
        for &(shape, bounds) in shapes {
            if let Primitive::Opacity { primitive, .. } = shape
                && let Some(rect) = bounds.intersect(&area)
            {
                bytes += PIECE_OVERHEAD + u64::from(rect.width()) * u64::from(rect.height()) * 4;
                if bytes > BUDGET {
                    return Some(Vec::new());
                }
                pieces.push((y, rect, primitive));
            }
        }
    }
    if pieces.len() < MIN_LAYERS {
        return Some(Vec::new());
    }
    let batch = pieces.len().div_ceil(BANDS as usize);
    std::thread::scope(|scope| {
        let workers = pieces
            .chunks(batch)
            .map(|chunk| {
                scope.spawn(move || {
                    let mut layers = Vec::with_capacity(chunk.len());
                    for &(y, rect, primitive) in chunk {
                        let mut layer = Pixmap::new(rect.width(), rect.height())?;
                        let local =
                            transform.post_translate(-(rect.x() as f32), -(rect.y() as f32));
                        if !paint_shape(&mut layer.as_mut(), primitive, local) {
                            return None;
                        }
                        layers.push((y, layer));
                    }
                    Some(layers)
                })
            })
            .collect::<Vec<_>>();
        let mut layers = Vec::with_capacity(pieces.len());
        for worker in workers {
            layers.extend(worker.join().ok()??);
        }
        Some(layers)
    })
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
    #[cfg(not(target_arch = "wasm32"))]
    let parallel = pixmap.height() >= 512 && shapes.len() >= 64;
    #[cfg(not(target_arch = "wasm32"))]
    let rows = pixmap.height().div_ceil(BANDS);
    #[cfg(not(target_arch = "wasm32"))]
    let layers = if parallel {
        let Some(layers) = prepare_layers(&shapes, transform, w, pixmap.height(), rows) else {
            return false;
        };
        layers
    } else {
        Vec::new()
    };
    #[cfg(target_arch = "wasm32")]
    let layers: [(u32, Pixmap); 0] = [];
    let band = |data: &mut [u8], y: u32| {
        let height = data.len() as u32 / (4 * w);
        let Some(mut pixels) = PixmapMut::from_bytes(data, w, height) else {
            return false;
        };
        let Some(area) = IntRect::from_xywh(0, y as i32, w, height) else {
            return false;
        };
        let matrix = transform.post_translate(0., -(y as f32));
        let mut ready = layers
            .iter()
            .skip(layers.partition_point(|(start, _)| *start < y));
        let mut scratch = Vec::new();
        for &(shape, bounds) in &shapes {
            let Some(rect) = bounds.intersect(&area) else {
                continue;
            };
            if let Primitive::Opacity { alpha, primitive } = shape {
                let x = rect.x() as usize;
                let top = rect.y() as usize - y as usize;
                let blend = Blend::Over(*alpha);
                if let Some((_, layer)) = ready.next() {
                    composite(&mut pixels, x, top, layer.as_ref(), blend);
                    continue;
                }
                scratch.clear();
                scratch.resize(rect.width() as usize * rect.height() as usize * 4, 0);
                let Some(mut layer) =
                    PixmapMut::from_bytes(&mut scratch, rect.width(), rect.height())
                else {
                    return false;
                };
                let local = transform.post_translate(-(rect.x() as f32), -(rect.y() as f32));
                if !paint_shape(&mut layer, primitive, local) {
                    return false;
                }
                composite(&mut pixels, x, top, layer.as_ref(), blend);
            } else if !paint_shape(&mut pixels, shape, matrix) {
                return false;
            }
        }
        true
    };
    // Disjoint scan lines can be painted independently without changing
    // depth order. Small previews don't need worker threads.
    #[cfg(not(target_arch = "wasm32"))]
    if parallel {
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

#[cfg(test)]
mod tests;
