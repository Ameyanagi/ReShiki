//! Tessellates scene primitives into a layered frame; shared by the paper and every preview program.

use super::{Camera, Document, World, dashes, layered, models3d, rgb, text_cache};
use iced::widget::canvas::{
    self, Path, Stroke,
    path::lyon_path::math::{Angle, Transform, point as lyon_point, vector},
};
use iced::{Color, Point, Rectangle};
use reshiki::{
    graphics::PathCommand,
    scene::{Primitive, primitives},
};
mod culling;
use culling::{picture_visible, text_visible};

pub(super) fn draw_document(
    frame: &mut layered::Frame<'_>,
    doc: &Document,
    camera: Camera,
    bounds: Rectangle,
) {
    draw_document_with_minimum_stroke(frame, doc, camera, bounds, 0.);
}

pub(super) fn draw_document_with_minimum_stroke(
    frame: &mut layered::Frame<'_>,
    doc: &Document,
    camera: Camera,
    bounds: Rectangle,
    minimum: f32,
) {
    draw_primitives(frame, &primitives(doc), camera, bounds, minimum);
}

pub(super) fn draw_primitives(
    frame: &mut layered::Frame<'_>,
    primitives: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    minimum: f32,
) {
    draw_primitives_with_opacity(frame, primitives, camera, bounds, minimum, 1.);
}

#[cfg(test)]
thread_local! {
    /// Primitives drawn by `draw_primitives`, so tests can see whether a
    /// redraw reused the scene geometry.
    pub(super) static DRAWN_PRIMITIVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Vector primitives sent through the live geometry builder.
    pub(super) static VECTOR_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Handle resolution may decode a mirrored picture; count it after culling.
    pub(super) static PICTURE_HANDLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn draw_primitives_with_opacity(
    frame: &mut layered::Frame<'_>,
    primitives: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    minimum: f32,
    opacity: f32,
) {
    let alpha = |mut color: Color| {
        color.a *= opacity;
        color
    };
    #[cfg(test)]
    DRAWN_PRIMITIVES.with(|n| n.set(n.get() + primitives.len()));
    for (i, primitive) in primitives.iter().enumerate() {
        #[cfg(test)]
        if !models3d::is_model(primitive) {
            VECTOR_BUILDS.update(|n| n + 1);
        }
        match primitive {
            // Each run of model primitives, a fading one included, is drawn
            // once, from its first, as image tiles.
            p if models3d::is_model(p) => {
                if !i
                    .checked_sub(1)
                    .and_then(|j| primitives.get(j))
                    .is_some_and(models3d::is_model)
                {
                    let rest = primitives.get(i..).unwrap_or_default();
                    let run = rest.iter().take_while(|p| models3d::is_model(p)).count();
                    let run = rest.get(..run).unwrap_or_default();
                    models3d::draw(frame, run, camera, bounds, opacity);
                }
            }
            Primitive::Opacity { alpha, primitive } => draw_primitives_with_opacity(
                frame,
                std::slice::from_ref(primitive.as_ref()),
                camera,
                bounds,
                minimum,
                opacity * alpha,
            ),
            Primitive::MoLevel { primitives, .. } => {
                draw_primitives_with_opacity(frame, primitives, camera, bounds, minimum, opacity)
            }
            Primitive::Picture(g) => {
                if let Some(picture) = &g.picture {
                    let width = g.axis_x.distance(World::default()) * camera.zoom;
                    let height = g.axis_y.distance(World::default()) * camera.zoom;
                    let center = camera.screen(
                        g.origin.offset(
                            (g.axis_x.x + g.axis_y.x) / 2.,
                            (g.axis_x.y + g.axis_y.y) / 2.,
                        ),
                        bounds,
                    );
                    let rect = Rectangle {
                        x: center.x - width / 2.,
                        y: center.y - height / 2.,
                        width,
                        height,
                    };
                    let angle = g.axis_x.y.atan2(g.axis_x.x);
                    if !picture_visible(rect, angle, bounds) {
                        continue;
                    }
                    let flip = g.axis_x.x * g.axis_y.y - g.axis_x.y * g.axis_y.x < 0.;
                    #[cfg(test)]
                    PICTURE_HANDLES.with(|n| n.set(n.get() + 1));
                    if let Some(handle) = picture.handle(flip) {
                        frame.split();
                        frame.draw_image(rect, canvas::Image::new(handle).rotation(angle));
                        frame.split();
                    }
                }
            }
            Primitive::Path {
                commands,
                style,
                filled,
            } => {
                let width = if style.width_pt > 0. {
                    (style.width() * camera.zoom).max(minimum)
                } else {
                    0.
                };
                let Some(path) = visible_path(commands, width, camera, bounds) else {
                    continue;
                };
                if *filled && let Some(c) = style.fill {
                    frame.fill(&path, alpha(rgb(c.rgb())));
                    // A fill-only path has no outline. Tiny Skia would paint
                    // a zero-width stroke as a hairline and blend the edge twice.
                    if width == 0. {
                        continue;
                    }
                }
                let dashes: Vec<_> = style.dashes().iter().map(|v| v * camera.zoom).collect();
                let stroke = Stroke::default()
                    .with_color(alpha(rgb(style.stroke.rgb())))
                    .with_width(width)
                    .with_line_cap(if style.round_caps() {
                        canvas::LineCap::Round
                    } else {
                        canvas::LineCap::Butt
                    })
                    .with_line_join(canvas::LineJoin::Round);
                if dashes.is_empty() {
                    frame.stroke(&path, stroke);
                } else {
                    frame.stroke(&dashes::dashed(&path, &dashes), stroke);
                }
            }
            Primitive::Halo { radius, primitives } => {
                draw_halo(frame, primitives, camera, bounds, *radius)
            }
            // Vector export only; the canvas draws the bond outlines.
            Primitive::Polyline { .. }
            | Primitive::Sphere { .. }
            | Primitive::Clip { .. }
            | Primitive::Ellipsoid { .. }
            | Primitive::ShadedQuad { .. }
            | Primitive::ShadedPolygon { .. }
            | Primitive::Contour { .. }
            | Primitive::Wire { .. }
            | Primitive::Card { .. }
            | Primitive::Surface { .. }
            | Primitive::Gradient { .. }
            | Primitive::Glow { .. } => {}
            Primitive::Line(a, b, width) => {
                let width = (*width * camera.zoom).max(minimum);
                if !off_screen([*a, *b], width, camera, bounds) {
                    frame.stroke(
                        &Path::line(camera.screen(*a, bounds), camera.screen(*b, bounds)),
                        Stroke::default()
                            .with_width(width)
                            .with_line_cap(canvas::LineCap::Round)
                            .with_color(alpha(Color::BLACK)),
                    );
                }
            }
            Primitive::Polygon(points) => {
                if off_screen(points.iter().copied(), 0., camera, bounds) {
                    continue;
                }
                let path = Path::new(|builder| {
                    if let Some(p) = points.first() {
                        builder.move_to(camera.screen(*p, bounds));
                        for p in points.iter().skip(1) {
                            builder.line_to(camera.screen(*p, bounds));
                        }
                        builder.close();
                    }
                });
                frame.fill(&path, alpha(Color::BLACK));
            }
            Primitive::Text { .. } => draw_text(frame, primitive, camera, bounds, opacity, None),
            Primitive::Rotated {
                pivot,
                angle,
                primitives,
            } => {
                let turn = Some((camera.screen(*pivot, bounds), *angle));
                for run in primitives {
                    draw_text(frame, run, camera, bounds, opacity, turn);
                }
            }
        }
    }
}

/// A text run, turned `turn.1` degrees clockwise about the screen point `turn.0`.
fn draw_text(
    frame: &mut layered::Frame<'_>,
    run: &Primitive,
    camera: Camera,
    bounds: Rectangle,
    opacity: f32,
    turn: Option<(Point, f32)>,
) {
    let Primitive::Text {
        position,
        text,
        size,
        color,
        style,
    } = run
    else {
        return;
    };
    let alpha = |mut color: Color| {
        color.a *= opacity;
        color
    };
    let at = camera.screen(*position, bounds);
    let underline_width = style
        .underline
        .then(|| reshiki::style::styled_text_width(text, *size, style));
    let underline = underline_width.map(|width| {
        let start = camera.screen(position.offset(0., *size * 0.95), bounds);
        let end = camera.screen(position.offset(width, *size * 0.95), bounds);
        let stroke = (*size * 0.045 * camera.zoom).max(0.5);
        Rectangle {
            x: start.x - stroke / 2. - 1.,
            y: start.y - stroke / 2. - 1.,
            width: end.x - start.x + stroke + 2.,
            height: stroke + 2.,
        }
    });
    let Some((paths, scale)) = outlined_text_visible(
        frame,
        text,
        *size,
        camera.zoom,
        *color,
        style,
        |rect, scale| text_visible(rect, at, scale, 0., turn, underline, bounds),
    ) else {
        return;
    };
    let (pivot, degrees) = turn.unwrap_or((at, 0.));
    let turned = Transform::translation(-pivot.x, -pivot.y)
        .then_rotate(Angle::degrees(degrees))
        .then_translate(vector(pivot.x, pivot.y));
    {
        let transform = text_transform(at, scale).then(&turned);
        for (path, color) in &paths.paths {
            frame.fill(&path.transform(&transform), alpha(*color));
        }
        if !paths.pictures.is_empty() {
            frame.split();
            for (rect, handle) in &paths.pictures {
                let rect = text_rect(*rect, at, scale);
                let centre = turned.transform_point(lyon_point(
                    rect.x + rect.width / 2.,
                    rect.y + rect.height / 2.,
                ));
                frame.draw_image(
                    Rectangle {
                        x: centre.x - rect.width / 2.,
                        y: centre.y - rect.height / 2.,
                        ..rect
                    },
                    canvas::Image::new(handle.clone())
                        .opacity(opacity)
                        .rotation(degrees.to_radians()),
                );
            }
            frame.split();
        }
    }
    if let Some(width) = underline_width {
        frame.stroke(
            &Path::line(
                camera.screen(position.offset(0.0, *size * 0.95), bounds),
                camera.screen(position.offset(width, *size * 0.95), bounds),
            )
            .transform(&turned),
            Stroke::default()
                .with_width((*size * 0.045 * camera.zoom).max(0.5))
                .with_color(alpha(rgb(*color))),
        );
    }
}

/// Text outlined at the zoom step nearest `zoom`, and the scale from it to `zoom`.
fn outlined_text_visible(
    frame: &layered::Frame<'_>,
    text: &str,
    size: f32,
    zoom: f32,
    color: [u8; 3],
    style: &reshiki::typography::TextStyle,
    visible: impl Fn(Option<Rectangle>, f32) -> bool,
) -> Option<(std::rc::Rc<text_cache::OutlinedText>, f32)> {
    let step = text_cache::zoom_step(zoom);
    let scale = zoom / step;
    let paths = if let Some(cache) = frame.text_cache {
        cache
            .borrow_mut()
            .get_visible(text, size, step, color, style, |rect| visible(rect, scale))?
    } else {
        if !visible(Some(text_cache::preflight_region(text, size, step)), scale)
            && let Some(rect) = text_cache::conservative_bounds(text, size, step, style)
            && !visible(Some(rect), scale)
        {
            return None;
        }
        let paths = std::rc::Rc::new(text_cache::outline(text, size, step, color, style));
        if !visible(paths.bounds, scale) {
            return None;
        }
        paths
    };
    Some((paths, scale))
}

fn text_transform(at: Point, scale: f32) -> Transform {
    Transform::scale(scale, scale).then_translate(vector(at.x, at.y))
}

/// `rect` from outlined text, placed the way `text_transform` places its paths.
fn text_rect(rect: Rectangle, at: Point, scale: f32) -> Rectangle {
    Rectangle {
        x: rect.x * scale + at.x,
        y: rect.y * scale + at.y,
        width: rect.width * scale,
        height: rect.height * scale,
    }
}

/// Whether `paths` drawn at `at`, scaled by `scale` and widened by `pad`,
/// reach the viewport `bounds`.
#[cfg(test)]
fn on_screen(
    paths: &text_cache::OutlinedText,
    at: Point,
    scale: f32,
    pad: f32,
    bounds: Rectangle,
) -> bool {
    text_visible(paths.bounds, at, scale, pad, None, None, bounds)
}

#[cfg(test)]
mod tests;

/// Paper-colored label halos: each label shape filled and stroked `radius` wider.
fn draw_halo(
    frame: &mut layered::Frame<'_>,
    primitives: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    radius: f32,
) {
    let spread = |width: f32| {
        Stroke::default()
            .with_color(Color::WHITE)
            .with_width((width + 2. * radius) * camera.zoom)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round)
    };
    for primitive in primitives {
        match primitive {
            Primitive::Opacity { primitive, .. } => draw_halo(
                frame,
                std::slice::from_ref(primitive.as_ref()),
                camera,
                bounds,
                radius,
            ),
            Primitive::Path {
                commands,
                style,
                filled,
            } => {
                let width = if style.width_pt > 0. {
                    style.width()
                } else {
                    0.
                };
                let stroke = spread(width);
                let Some(path) = visible_path(commands, stroke.width, camera, bounds) else {
                    continue;
                };
                if *filled && style.fill.is_some() {
                    frame.fill(&path, Color::WHITE);
                }
                frame.stroke(&path, stroke);
            }
            Primitive::Line(a, b, width) => {
                let stroke = spread(*width);
                if !off_screen([*a, *b], stroke.width, camera, bounds) {
                    frame.stroke(
                        &Path::line(camera.screen(*a, bounds), camera.screen(*b, bounds)),
                        stroke,
                    );
                }
            }
            Primitive::Polygon(points) => {
                if off_screen(points.iter().copied(), spread(0.).width, camera, bounds) {
                    continue;
                }
                let path = Path::new(|builder| {
                    if let Some(p) = points.first() {
                        builder.move_to(camera.screen(*p, bounds));
                        for p in points.iter().skip(1) {
                            builder.line_to(camera.screen(*p, bounds));
                        }
                        builder.close();
                    }
                });
                frame.fill(&path, Color::WHITE);
                frame.stroke(&path, spread(0.));
            }
            Primitive::Text {
                position,
                text,
                size,
                color,
                style,
            } => {
                let at = camera.screen(*position, bounds);
                let Some((paths, scale)) = outlined_text_visible(
                    frame,
                    text,
                    *size,
                    camera.zoom,
                    *color,
                    style,
                    |rect, scale| {
                        text_visible(rect, at, scale, spread(0.).width, None, None, bounds)
                    },
                ) else {
                    continue;
                };
                let transform = text_transform(at, scale);
                for (path, _) in &paths.paths {
                    let path = path.transform(&transform);
                    frame.fill(&path, Color::WHITE);
                    frame.stroke(&path, spread(0.));
                }
            }
            Primitive::Picture(_)
            | Primitive::Polyline { .. }
            | Primitive::Clip { .. }
            | Primitive::Rotated { .. }
            | Primitive::MoLevel { .. }
            | Primitive::Halo { .. }
            | Primitive::Sphere { .. }
            | Primitive::Ellipsoid { .. }
            | Primitive::ShadedQuad { .. }
            | Primitive::ShadedPolygon { .. }
            | Primitive::Contour { .. }
            | Primitive::Wire { .. }
            | Primitive::Card { .. }
            | Primitive::Surface { .. }
            | Primitive::Gradient { .. }
            | Primitive::Glow { .. } => {}
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Tests turn culling off to render the unculled reference.
    pub(super) static CULL: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

fn cull() -> bool {
    #[cfg(test)]
    return CULL.with(std::cell::Cell::get);
    #[cfg(not(test))]
    true
}

/// Whether a shape through `points` (a curve's control points bound it), widened
/// by its stroke `width` and a pixel of antialiasing, misses the viewport.
fn off_screen(
    points: impl IntoIterator<Item = World>,
    width: f32,
    camera: Camera,
    bounds: Rectangle,
) -> bool {
    let (mut lo, mut hi) = (
        World::new(f32::MAX, f32::MAX),
        World::new(f32::MIN, f32::MIN),
    );
    for p in points {
        let p = camera.screen(p, bounds);
        (lo.x, lo.y) = (lo.x.min(p.x), lo.y.min(p.y));
        (hi.x, hi.y) = (hi.x.max(p.x), hi.y.max(p.y));
    }
    let pad = width + 1.;
    cull()
        && (hi.x < -pad || hi.y < -pad || lo.x > bounds.width + pad || lo.y > bounds.height + pad)
}

/// The subpaths that can reach the viewport, in screen space, or `None` when
/// none can. One path may hold a whole drawing's bonds; a dropped subpath only
/// adds winding, a stroke or dashes inside its own bounds, which are off screen.
fn visible_path(
    commands: &[PathCommand],
    width: f32,
    camera: Camera,
    bounds: Rectangle,
) -> Option<Path> {
    let mut visible = false;
    let path = Path::new(|b| {
        let subpaths = commands.chunk_by(|_, c| !matches!(c, PathCommand::Move(_)));
        for subpath in subpaths {
            let points = subpath.iter().flat_map(|c| {
                match *c {
                    PathCommand::Move(p) | PathCommand::Line(p) => [None, None, Some(p)],
                    PathCommand::Cubic(a, z, p) => [Some(a), Some(z), Some(p)],
                    PathCommand::Close => [None; 3],
                }
                .into_iter()
                .flatten()
            });
            // A path that does not begin with a move starts from the screen origin.
            let moves = matches!(subpath.first(), Some(PathCommand::Move(_)));
            if moves && off_screen(points, width, camera, bounds) {
                continue;
            }
            visible = true;
            for c in subpath {
                match c {
                    PathCommand::Move(p) => b.move_to(camera.screen(*p, bounds)),
                    PathCommand::Line(p) => b.line_to(camera.screen(*p, bounds)),
                    PathCommand::Cubic(a, z, p) => b.bezier_curve_to(
                        camera.screen(*a, bounds),
                        camera.screen(*z, bounds),
                        camera.screen(*p, bounds),
                    ),
                    PathCommand::Close => b.close(),
                }
            }
        }
    });
    visible.then_some(path)
}
