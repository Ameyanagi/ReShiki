//! SVG serialization of the scene primitives.

use super::{Document, Primitive, STYLE, bounds};
use std::{cell::RefCell, collections::HashMap};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn render_svg(
    doc: &Document,
    drawing: Vec<Primitive>,
    paper: Option<[u8; 3]>,
    frame_pt: Option<[f32; 2]>,
) -> String {
    let (mut lo, mut hi) = bounds(&drawing);
    let (w, h) = (hi.x - lo.x, hi.y - lo.y);
    let [width, height] = if let Some([width, height]) = frame_pt {
        // Grow the viewBox in just one dimension. Paper and masks use the
        // expanded bounds too, including the new margins on either side.
        let units = (w / width).max(h / height);
        let dx = (width * units - w).max(0.) / 2.;
        let dy = (height * units - h).max(0.) / 2.;
        lo = lo.offset(-dx, -dy);
        hi = hi.offset(dx, dy);
        [width, height]
    } else {
        [w * STYLE.points_per_world(), h * STYLE.points_per_world()]
    };
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}pt\" height=\"{}pt\">\n",
        lo.x,
        lo.y,
        hi.x - lo.x,
        hi.y - lo.y,
        width,
        height
    );
    let theme = doc.canvas_theme;
    if let Some([r, g, b]) = paper {
        s.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"rgb({r},{g},{b})\"/>\n",
            lo.x,
            lo.y,
            hi.x - lo.x,
            hi.y - lo.y
        ));
    }
    let frame = Frame {
        theme,
        paper,
        lo,
        hi,
        exact_surface: false,
        gradients: Default::default(),
        font_ascents: Default::default(),
    };
    let mut content = String::new();
    push_svg(&mut content, drawing, &frame, &mut 0);
    s.push_str(&content);
    s.push_str("</svg>\n");
    s
}

/// `drawing` alone over `lo..hi`, one SVG unit per drawing unit, in the light
/// theme and without a background.
pub(super) fn render_part(drawing: Vec<Primitive>, lo: super::Point, hi: super::Point) -> String {
    render_part_on(drawing, lo, hi, Default::default(), None)
}

pub(super) fn render_part_on(
    drawing: Vec<Primitive>,
    lo: super::Point,
    hi: super::Point,
    theme: crate::canvas_theme::CanvasTheme,
    paper: Option<[u8; 3]>,
) -> String {
    render_part_with(drawing, lo, hi, theme, paper, false)
}

pub(super) fn render_raster_part_on(
    drawing: Vec<Primitive>,
    lo: super::Point,
    hi: super::Point,
    theme: crate::canvas_theme::CanvasTheme,
    paper: Option<[u8; 3]>,
) -> String {
    render_part_with(drawing, lo, hi, theme, paper, true)
}

fn render_part_with(
    drawing: Vec<Primitive>,
    lo: super::Point,
    hi: super::Point,
    theme: crate::canvas_theme::CanvasTheme,
    paper: Option<[u8; 3]>,
    exact_surface: bool,
) -> String {
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    let frame = Frame {
        theme,
        paper,
        lo,
        hi,
        exact_surface,
        gradients: Default::default(),
        font_ascents: Default::default(),
    };
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {width} {height}\" width=\"{width}\" height=\"{height}\">",
        lo.x, lo.y
    );
    let mut content = String::new();
    push_svg(&mut content, drawing, &frame, &mut 0);
    s.push_str(&content);
    s.push_str("</svg>");
    s
}

struct Frame {
    theme: crate::canvas_theme::CanvasTheme,
    /// The painted background; `None` leaves the surround transparent.
    paper: Option<[u8; 3]>,
    lo: super::Point,
    hi: super::Point,
    /// Preserve exact surface path coordinates when rasterizing canvas tiles
    /// so translation never flips hundredth-unit rounding across zero or binades.
    exact_surface: bool,
    /// Serial for gradient, clip and filter IDs.
    gradients: std::cell::Cell<usize>,
    /// Ascent per em by CSS family, bold and italic, shared by text and halos.
    font_ascents: RefCell<HashMap<(String, bool, bool), f32>>,
}

/// A gradient definition in drawing units with exact stop colors, and its ID.
fn gradient(
    frame: &Frame,
    kind: &str,
    geometry: &str,
    stops: &[(f32, [u8; 3])],
) -> (String, String) {
    frame.gradients.set(frame.gradients.get() + 1);
    let id = format!("reshiki-3d-{}", frame.gradients.get());
    let stops: String = stops
        .iter()
        .map(|(offset, [r, g, b])| {
            format!("<stop offset=\"{offset}\" stop-color=\"rgb({r},{g},{b})\"/>")
        })
        .collect();
    (
        format!(
            "<defs><{kind} id=\"{id}\" gradientUnits=\"userSpaceOnUse\" {geometry}>{stops}</{kind}></defs>"
        ),
        id,
    )
}

fn outline_paint(outline: Option<super::Outline>) -> String {
    outline.map_or_else(String::new, |o| {
        let [r, g, b] = o.color;
        format!(
            " stroke=\"rgb({r},{g},{b})\" stroke-opacity=\"{}\" stroke-width=\"{}\"",
            o.alpha, o.width
        )
    })
}

/// Appends 3D-model path data: a command letter, then numbers to a
/// hundredth of a drawing unit, written in place as these paths are long.
fn push_command(d: &mut String, letter: char, numbers: &[f32]) {
    use std::fmt::Write as _;
    d.push(letter);
    for (k, v) in numbers.iter().enumerate() {
        if k > 0 {
            d.push(' ');
        }
        let hundredths = (v * 100.).round() as i64;
        if hundredths < 0 {
            d.push('-');
        }
        let n = hundredths.unsigned_abs();
        let _ = write!(d, "{}", n / 100);
        let fraction = n % 100;
        if fraction != 0 {
            d.push('.');
            d.push((b'0' + (fraction / 10) as u8) as char);
            if !fraction.is_multiple_of(10) {
                d.push((b'0' + (fraction % 10) as u8) as char);
            }
        }
    }
}

/// Fitted surface paths in relative commands, to a hundredth of a unit:
/// they are long, and small offsets print shorter. Offsets are taken between
/// rounded points, so rounding never accumulates along a path.
fn surface_data(commands: &[crate::graphics::PathCommand]) -> String {
    use crate::graphics::PathCommand;
    let hundredths = |p: super::Point| [p.x, p.y].map(|v| (v * 100.).round());
    let mut d = String::new();
    let (mut at, mut start) = ([0.; 2], [0.; 2]);
    let push = |d: &mut String, letter, points: &[super::Point], at: &mut [f32; 2]| {
        let from = *at;
        let numbers: Vec<f32> = points
            .iter()
            .flat_map(|&p| {
                let [x, y] = hundredths(p);
                [(x - from[0]) / 100., (y - from[1]) / 100.]
            })
            .collect();
        if let Some(&last) = points.last() {
            *at = hundredths(last);
        }
        push_command(d, letter, &numbers);
    };
    for command in commands {
        match command {
            PathCommand::Move(p) => {
                // An absolute move keeps each subpath independent of the last.
                push_command(&mut d, 'M', &[p.x, p.y]);
                at = hundredths(*p);
                start = at;
            }
            PathCommand::Line(p) => push(&mut d, 'l', &[*p], &mut at),
            PathCommand::Cubic(a, b, c) => push(&mut d, 'c', &[*a, *b, *c], &mut at),
            PathCommand::Close => {
                d.push('z');
                at = start;
            }
        }
    }
    d
}

/// Path data through `points`, each run of steps between points on the
/// circle about `center` drawn as one arc of it, so a ball's rim stays round
/// at any zoom.
fn ring_data(points: &[super::Point], closed: bool, center: super::Point, radius: f32) -> String {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return String::new();
    };
    let on_rim = |p: super::Point| (p.distance(center) - radius).abs() <= radius * 2e-3;
    // A step along the rim: its direction and the angle it turns.
    let arc = |a: super::Point, p: super::Point| {
        let chord = a.distance(p);
        (radius > 0. && on_rim(a) && on_rim(p) && chord < radius * 0.8).then(|| {
            let turn = (a.x - center.x) * (p.y - center.y) - (a.y - center.y) * (p.x - center.x);
            (turn > 0., 2. * (chord / (2. * radius)).asin())
        })
    };
    let mut d = String::new();
    push_command(&mut d, 'M', &[first.x, first.y]);
    let mut pending: Option<(bool, f32, super::Point)> = None;
    let flush = |d: &mut String, pending: &mut Option<(bool, f32, super::Point)>| {
        if let Some((sweep, _, end)) = pending.take() {
            let sweep = if sweep { 1. } else { 0. };
            push_command(d, 'A', &[radius, radius, 0., 0., sweep, end.x, end.y]);
        }
    };
    let closing = closed.then_some((last, first));
    let steps = points.iter().copied().zip(points.iter().copied().skip(1));
    for (a, p) in steps.chain(closing) {
        match (arc(a, p), pending) {
            (Some((sweep, angle)), Some((along, turned, _)))
                if sweep == along && turned + angle < 3. =>
            {
                pending = Some((sweep, turned + angle, p));
            }
            (step, _) => {
                flush(&mut d, &mut pending);
                match step {
                    Some((sweep, angle)) => pending = Some((sweep, angle, p)),
                    None => push_command(&mut d, 'L', &[p.x, p.y]),
                }
            }
        }
    }
    flush(&mut d, &mut pending);
    if closed {
        d.push('Z');
    }
    d
}

fn push_svg(s: &mut String, drawing: Vec<Primitive>, frame: &Frame, halos: &mut usize) {
    let theme = frame.theme;
    let [r, g, b] = theme.color([0; 3]);
    let ink = format!("rgb({r},{g},{b})");
    for p in drawing {
        match p {
            Primitive::Clip { corners, primitives } => {
                frame.gradients.set(frame.gradients.get() + 1);
                let id = format!("reshiki-table-cell-{}", frame.gradients.get());
                let points = corners.iter().map(|p| format!("{},{}", p.x, p.y)).collect::<Vec<_>>().join(" ");
                s.push_str(&format!("<defs><clipPath id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><polygon points=\"{points}\"/></clipPath></defs>"));
                let mut inner = String::new();
                for primitive in primitives {
                    if frame.paper.is_none()
                        && let Primitive::Halo { radius, primitives } = primitive {
                        // A transparent halo also removes earlier cells' ink,
                        // but only inside this cell. Flush its preceding ink
                        // before applying that clipped knockout to the scene.
                        if !inner.is_empty() {
                            s.push_str(&format!("<g clip-path=\"url(#{id})\">{inner}</g>"));
                            inner.clear();
                        }
                        knockout(s, &primitives, radius, frame, halos, Some(&id));
                    } else {
                        push_svg(&mut inner, vec![primitive], frame, halos);
                    }
                }
                if !inner.is_empty() { s.push_str(&format!("<g clip-path=\"url(#{id})\">{inner}</g>")); }
            }
            Primitive::Opacity { alpha, primitive } => {
                let mut inner = String::new();
                push_svg(&mut inner, vec![*primitive], frame, halos);
                s.push_str(&format!("<g opacity=\"{alpha}\">{inner}</g>"));
            }
            Primitive::Rotated {
                pivot,
                angle,
                primitives,
            } => {
                let mut inner = String::new();
                push_svg(&mut inner, primitives, frame, halos);
                s.push_str(&format!(
                    "<g transform=\"rotate({angle} {} {})\">{inner}</g>",
                    pivot.x, pivot.y
                ));
            }
            Primitive::MoLevel { level, primitives } => {
                use reshiki_qcdata::Spin;
                let mut hit = String::new();
                for (k, p) in level.hit.iter().enumerate() {
                    push_command(&mut hit, if k == 0 { 'M' } else { 'L' }, &[p.x, p.y]);
                }
                let spin = match level.spin {
                    Some(Spin::Alpha) => " data-spin=\"alpha\"",
                    Some(Spin::Beta) => " data-spin=\"beta\"",
                    None => "",
                };
                let degenerate = match level.degenerate.as_slice() {
                    [] => String::new(),
                    set => {
                        let set: Vec<_> = set.iter().map(usize::to_string).collect();
                        format!(" data-degenerate=\"{}\"", set.join(" "))
                    }
                };
                let label = escape(&level.label);
                let energy = format!("{:.2}", level.energy_ev);
                // Screen readers say "minus" for U+2212, as in "HOMO−1".
                let spoken = energy.replacen('-', "\u{2212}", 1);
                s.push_str(&format!(
                    "<g class=\"mo-level\" tabindex=\"0\" role=\"button\" aria-label=\"{label}, {spoken} eV\" data-column=\"{}\" data-index=\"{}\"{spin} data-label=\"{label}\" data-energy-ev=\"{energy}\" data-occupation=\"{}\"{degenerate}><path d=\"{hit}Z\" fill=\"none\" pointer-events=\"all\"/>",
                    level.column, level.index, level.occupation,
                ));
                push_svg(s, primitives, frame, halos);
                s.push_str("</g>");
            }
            Primitive::Halo { radius, primitives } => {
                if let Some([r, g, b]) = frame.paper {
                    push_halo(s, &primitives, radius, &format!("rgb({r},{g},{b})"), frame);
                } else {
                    knockout(s, &primitives, radius, frame, halos, None);
                }
            }
            Primitive::Picture(g) => {
                use base64::Engine as _;
                if let Some(picture) = &g.picture {
                    let data = base64::engine::general_purpose::STANDARD.encode(picture.png());
                    s.push_str(&format!("<image id=\"reshiki-picture-{}\" width=\"1\" height=\"1\" preserveAspectRatio=\"none\" transform=\"matrix({} {} {} {} {} {})\" href=\"data:image/png;base64,{}\"/>",g.id,g.axis_x.x,g.axis_x.y,g.axis_y.x,g.axis_y.y,g.origin.x,g.origin.y,data));
                }
            }
            Primitive::Path {
                commands,
                style,
                filled,
            } => {
                let stroke = theme.color(style.stroke.rgb());
                let fill = style.fill.map(|color| theme.color(color.rgb()));
                let path = path_data(&commands);
                let fill = if filled {
                    fill.map(|c| format!("rgb({},{},{})", c[0], c[1], c[2]))
                        .unwrap_or_else(|| "none".into())
                } else {
                    "none".into()
                };
                let dashes = style
                    .dashes()
                    .iter()
                    .map(f32::to_string)
                    .collect::<Vec<_>>()
                    .join(" ");
                let dash = if dashes.is_empty() {
                    String::new()
                } else {
                    format!(" stroke-dasharray=\"{dashes}\"")
                };
                s.push_str(&format!("<path d=\"{path}\" fill=\"{fill}\" stroke=\"rgb({},{},{})\" stroke-width=\"{}\" stroke-linecap=\"{}\" stroke-linejoin=\"round\"{dash}/>",stroke[0],stroke[1],stroke[2],style.width(),if style.round_caps() { "round" } else { "butt" }));
            }
            Primitive::Line(a, b, w) => {
                s.push_str(&format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{ink}\" stroke-width=\"{w}\" stroke-linecap=\"round\"/>",a.x,a.y,b.x,b.y));
            }
            Primitive::Polyline {
                points,
                closed,
                width,
                color,
            } => {
                let [r, g, b] = theme.color(color.rgb());
                let mut d = points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("{}{},{}", if i == 0 { 'M' } else { 'L' }, p.x, p.y))
                    .collect::<String>();
                if closed {
                    d.push('Z');
                }
                s.push_str(&format!("<path d=\"{d}\" fill=\"none\" stroke=\"rgb({r},{g},{b})\" stroke-width=\"{width}\" stroke-linecap=\"butt\" stroke-linejoin=\"miter\" stroke-miterlimit=\"4\"/>"));
            }
            Primitive::Polygon(points) => {
                s.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"{ink}\"/>",
                    points
                        .iter()
                        .map(|p| format!("{},{}", p.x, p.y))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }
            Primitive::Sphere {
                center,
                radius,
                focal,
                stops,
                outline,
                contact,
            } => {
                // `fr` is SVG 2: the vendored usvg 0.45 behind PNG and PDF
                // export ignores it and starts the gradient at radius 0.
                let (defs, id) = gradient(
                    frame,
                    "radialGradient",
                    &format!(
                        "cx=\"{}\" cy=\"{}\" r=\"{radius}\" fx=\"{}\" fy=\"{}\" fr=\"{}\"",
                        center.x,
                        center.y,
                        focal.x,
                        focal.y,
                        radius * crate::models3d::FOCAL_RADIUS
                    ),
                    &stops,
                );
                let Some(contact) = contact else {
                    s.push_str(&format!(
                        "{defs}<circle cx=\"{}\" cy=\"{}\" r=\"{radius}\" fill=\"url(#{id})\"{}/>",
                        center.x,
                        center.y,
                        outline_paint(outline)
                    ));
                    continue;
                };
                let region: String = contact
                    .region
                    .iter()
                    .map(|contour| ring_data(contour, true, center, radius))
                    .collect();
                s.push_str(&format!(
                    "{defs}<path d=\"{region}\" fill-rule=\"evenodd\" fill=\"url(#{id})\"/>"
                ));
                if outline.is_some() {
                    let edges: String = contact
                        .rim
                        .iter()
                        .map(|run| ring_data(run, false, center, radius))
                        .chain(
                            contact
                                .seams
                                .iter()
                                .map(|run| ring_data(run, false, center, 0.)),
                        )
                        .collect();
                    if !edges.is_empty() {
                        s.push_str(&format!(
                            "<path d=\"{}\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}/>",
                            edges.trim_end(),
                            outline_paint(outline)
                        ));
                    }
                }
            }
            Primitive::Ellipsoid { center, axes, focal, stops, outline, section } => {
                let [a, b] = axes.map(|a| a.x.hypot(a.y));
                let angle = axes[0].y.atan2(axes[0].x).to_degrees();
                let (defs, id) = gradient(
                    frame,
                    "radialGradient",
                    &format!(
                        "cx=\"0\" cy=\"0\" r=\"1\" fx=\"{}\" fy=\"{}\" fr=\"{}\" gradientTransform=\"scale({a} {b})\"",
                        focal.x, focal.y, crate::models3d::FOCAL_RADIUS
                    ),
                    &stops,
                );
                s.push_str(&format!(
                    "{defs}<g transform=\"translate({} {}) rotate({angle})\"><ellipse rx=\"{a}\" ry=\"{b}\" fill=\"url(#{id})\"{}/></g>",
                    center.x, center.y, outline_paint(outline)
                ));
                if let Some(section) = section {
                    let octant = ring_data(&section.octant, true, center, 0.);
                    let arcs: String = section.arcs.iter().map(|arc| ring_data(arc, false, center, 0.)).collect();
                    let [r, g, b] = section.fill;
                    let [sr, sg, sb] = section.color;
                    s.push_str(&format!(
                        "<path d=\"{octant}\" fill=\"rgb({r},{g},{b})\" stroke=\"rgb({sr},{sg},{sb})\" stroke-width=\"{}\" stroke-linejoin=\"round\"/><path d=\"{arcs}\" fill=\"none\" stroke=\"rgb({sr},{sg},{sb})\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
                        section.width, section.width
                    ));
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
                let (defs, id) = gradient(
                    frame,
                    "linearGradient",
                    &format!(
                        "x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                        from.x, from.y, to.x, to.y
                    ),
                    &stops,
                );
                use std::fmt::Write as _;
                let [a, b, c, d] = &corners;
                let _ = write!(s, "{defs}<polygon points=\"{},{}", a.x, a.y);
                for p in [b, c, d].into_iter().chain(&cap) {
                    let _ = write!(s, " {},{}", p.x, p.y);
                }
                let _ = write!(s, "\" fill=\"url(#{id})\"/>");
                if outline.is_some() {
                    let paint = outline_paint(outline);
                    if cap.is_empty() {
                        let _ = write!(
                            s,
                            "<path d=\"M{} {} L{} {} M{} {} L{} {}\" fill=\"none\"{paint}/>",
                            a.x, a.y, b.x, b.y, d.x, d.y, c.x, c.y
                        );
                    } else {
                        let _ = write!(s, "<path d=\"M{} {}", c.x, c.y);
                        for p in std::iter::once(d).chain(&cap).chain([a, b]) {
                            let _ = write!(s, " L{} {}", p.x, p.y);
                        }
                        let _ = write!(s, "\" fill=\"none\" stroke-linejoin=\"round\"{paint}/>");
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
                let (defs, id) = gradient(
                    frame,
                    "linearGradient",
                    &format!(
                        "x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                        from.x, from.y, to.x, to.y
                    ),
                    &stops,
                );
                s.push_str(&defs);
                if let (Some(_), [a, b, .., c, d]) = (outline, points.as_slice()) {
                    let paint = outline_paint(outline);
                    s.push_str(&format!(
                        "<path d=\"M{} {} L{} {} M{} {} L{} {}\" fill=\"none\"{paint}/>",
                        b.x, b.y, a.x, a.y, c.x, c.y, d.x, d.y
                    ));
                }
                s.push_str(&format!(
                    "<polygon points=\"{}\" fill=\"url(#{id})\"/>",
                    points
                        .iter()
                        .map(|p| format!("{},{}", p.x, p.y))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }
            Primitive::Contour { polygons, outline } => {
                let path: String = polygons
                    .iter()
                    .filter_map(|polygon| {
                        let (first, rest) = polygon.split_first()?;
                        let mut d = format!("M{} {}", first.x, first.y);
                        for p in rest {
                            d.push_str(&format!(" L{} {}", p.x, p.y));
                        }
                        d.push_str(" Z ");
                        Some(d)
                    })
                    .collect();
                s.push_str(&format!(
                    "<path d=\"{}\" fill=\"none\" stroke-linejoin=\"round\"{}/>",
                    path.trim_end(),
                    outline_paint(Some(outline))
                ));
            }
            Primitive::Wire {
                from,
                to,
                width,
                color: [r, g, b],
                dash,
            } => s.push_str(&format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"rgb({r},{g},{b})\" stroke-width=\"{width}\" {}/>",
                from.x,
                from.y,
                to.x,
                to.y,
                if dash > 0. {
                    format!("stroke-dasharray=\"{dash} {dash}\"")
                } else {
                    "stroke-linecap=\"round\"".into()
                }
            )),
            Primitive::Gradient {
                commands,
                frame: [o, x, y],
                radial,
                from,
                to,
                stops,
            } => {
                frame.gradients.set(frame.gradients.get() + 1);
                let id = format!("{}{}", super::GRADIENT_ID, frame.gradients.get());
                let geometry = if radial {
                    format!(
                        "radialGradient id=\"{id}\" cx=\"{}\" cy=\"{}\" r=\"{}\"",
                        from[0],
                        from[1],
                        (to[0] - from[0]).hypot(to[1] - from[1])
                    )
                } else {
                    format!(
                        "linearGradient id=\"{id}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                        from[0], from[1], to[0], to[1]
                    )
                };
                let stops: String = stops
                    .iter()
                    .map(|(offset, [r, g, b], alpha)| {
                        format!("<stop offset=\"{offset}\" stop-color=\"rgb({r},{g},{b})\" stop-opacity=\"{alpha}\"/>")
                    })
                    .collect();
                let tag = if radial { "radialGradient" } else { "linearGradient" };
                s.push_str(&format!(
                    "<defs><{geometry} gradientUnits=\"userSpaceOnUse\" gradientTransform=\"matrix({} {} {} {} {} {})\">{stops}</{tag}></defs><path d=\"{}\" fill=\"url(#{id})\"/>",
                    x.x,
                    x.y,
                    y.x,
                    y.y,
                    o.x,
                    o.y,
                    path_data(&commands)
                ));
            }
            Primitive::Glow {
                commands,
                color: [r, g, b],
                alpha,
                spread,
                blur,
            } => {
                frame.gradients.set(frame.gradients.get() + 1);
                let id = format!("reshiki-glow-{}", frame.gradients.get());
                // The blur's own region, so nothing of the glow is clipped.
                let (lo, hi) = super::bounds(&[Primitive::Glow {
                    commands: commands.clone(),
                    color: [r, g, b],
                    alpha,
                    spread,
                    blur,
                }]);
                s.push_str(&format!(
                    "<defs><filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><feGaussianBlur stdDeviation=\"{blur}\"/></filter></defs><g opacity=\"{alpha}\" filter=\"url(#{id})\"><path d=\"{}\" fill=\"rgb({r},{g},{b})\" stroke=\"rgb({r},{g},{b})\" stroke-width=\"{}\" stroke-linejoin=\"round\"/></g>",
                    lo.x,
                    lo.y,
                    hi.x - lo.x,
                    hi.y - lo.y,
                    path_data(&commands),
                    2. * spread
                ));
            }
            Primitive::Surface { mut groups } => {
                // The rasterizer expands strokes before applying the viewBox.
                // Keep that arithmetic local even on a far-away canvas tile.
                if frame.exact_surface {
                    let (x, y) = (frame.lo.x.round(), frame.lo.y.round());
                    s.push_str(&format!("<g transform=\"translate({x} {y})\">"));
                    // Panel offsets are sums of frame and caption sizes. Reapply
                    // the cache grid to absorb rounding in those translations.
                    for group in &mut groups {
                        group.align_to_grid(super::Point::new(x, y));
                    }
                }
                let surface_path = |commands: &[crate::graphics::PathCommand]| {
                    if frame.exact_surface {
                        path_data(commands)
                    } else {
                        surface_data(commands)
                    }
                };
                for group in groups {
                    if group.alpha < 1. {
                        s.push_str(&format!("<g opacity=\"{}\">", group.alpha));
                    }
                    for fill in group.fills {
                        let region = surface_path(&fill.region);
                        let [r, g, b] = fill.color;
                        s.push_str(&format!(
                            "<path d=\"{region}\" fill=\"rgb({r},{g},{b})\" fill-rule=\"nonzero\"/>"
                        ));
                        if !fill.tones.is_empty() {
                            frame.gradients.set(frame.gradients.get() + 1);
                            let id = format!("reshiki-surface-{}", frame.gradients.get());
                            s.push_str(&format!(
                                "<defs><clipPath id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"{region}\" clip-rule=\"nonzero\"/></clipPath></defs><g clip-path=\"url(#{id})\">"
                            ));
                            for (commands, [r, g, b]) in fill.tones {
                                s.push_str(&format!(
                                    "<path d=\"{}\" fill=\"rgb({r},{g},{b})\" fill-rule=\"nonzero\"/>",
                                    surface_path(&commands)
                                ));
                            }
                            s.push_str("</g>");
                        }
                    }
                    // Butt ends: a run ends exactly where a nearer lobe or a
                    // ball hides it, and a round cap would poke past that.
                    for stroke in group.strokes {
                        s.push_str(&format!(
                            "<path d=\"{}\" fill=\"none\" stroke-linejoin=\"round\"{}/>",
                            surface_path(&stroke.paths),
                            outline_paint(Some(stroke.outline))
                        ));
                    }
                    if group.alpha < 1. {
                        s.push_str("</g>");
                    }
                }
                if frame.exact_surface {
                    s.push_str("</g>");
                }
            }
            Primitive::Card {
                lo,
                hi,
                radius,
                fill: [r, g, b],
                outline,
            } => s.push_str(&format!(
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{radius}\" fill=\"rgb({r},{g},{b})\"{}/>",
                lo.x,
                lo.y,
                hi.x - lo.x,
                hi.y - lo.y,
                outline_paint(Some(outline))
            )),
            Primitive::Text {
                position,
                text,
                size,
                color,
                style,
            } => {
                let [r, g, b] = theme.color(color);
                push_text(
                    s,
                    position,
                    &text,
                    size,
                    &style,
                    &format!("fill=\"rgb({r},{g},{b})\""),
                    frame,
                );
            }
        }
    }
}

/// Knock the halo out of everything painted before it. A cell supplies its
/// clip so the destination shows through only inside that affine boundary.
fn knockout(
    s: &mut String,
    primitives: &[Primitive],
    radius: f32,
    frame: &Frame,
    halos: &mut usize,
    clip: Option<&str>,
) {
    *halos += 1;
    let id = format!("reshiki-label-halo-{halos}");
    let (lo, hi) = (frame.lo, frame.hi);
    let mut mask = format!(
        "<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"white\"/><g id=\"{id}-ink\">",
        lo.x,
        lo.y,
        hi.x - lo.x,
        hi.y - lo.y,
        lo.x,
        lo.y,
        hi.x - lo.x,
        hi.y - lo.y,
    );
    if let Some(clip) = clip {
        mask.push_str(&format!("<g clip-path=\"url(#{clip})\">"));
    }
    push_halo(&mut mask, primitives, radius, "black", frame);
    if clip.is_some() {
        mask.push_str("</g>");
    }
    mask.push_str("</g></mask>");
    let earlier = std::mem::take(s);
    s.push_str(&format!("{mask}<g mask=\"url(#{id})\">{earlier}</g>"));
}

fn path_data(commands: &[crate::graphics::PathCommand]) -> String {
    use crate::graphics::PathCommand;
    use std::fmt::Write as _;
    let mut path = String::new();
    for c in commands {
        match c {
            PathCommand::Move(p) => {
                let _ = write!(path, "M{} {} ", p.x, p.y);
            }
            PathCommand::Line(p) => {
                let _ = write!(path, "L{} {} ", p.x, p.y);
            }
            PathCommand::Cubic(a, b, c) => {
                let _ = write!(path, "C{} {} {} {} {} {} ", a.x, a.y, b.x, b.y, c.x, c.y);
            }
            PathCommand::Close => path.push_str("Z "),
        }
    }
    path
}

fn push_text(
    s: &mut String,
    position: super::Point,
    text: &str,
    size: f32,
    style: &crate::typography::TextStyle,
    paint: &str,
    frame: &Frame,
) {
    let ascent_ratio = *frame
        .font_ascents
        .borrow_mut()
        .entry((style.family.clone(), style.bold, style.italic))
        .or_insert_with(|| crate::style::svg_ascent_ratio(style));
    let style_size = style.size();
    let full_ascent = ascent_ratio * style_size;
    // Keep the arithmetic order for runs that already used the export face.
    let ascent = if style_size > 0.0 {
        full_ascent * size / style_size
    } else {
        full_ascent
    };
    let baseline_y = position.y + ascent;
    s.push_str(&format!("<text xml:space=\"preserve\" x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{size}\" font-weight=\"{}\" font-style=\"{}\" text-decoration=\"{}\" {paint}>{}</text>",position.x,baseline_y,escape(&style.family),if style.bold {"bold"} else {"normal"},if style.italic {"italic"} else {"normal"},if style.underline {"underline"} else {"none"},escape(text)));
}

/// The halo shapes: each label shape filled and stroked `radius` wider in `color`.
fn push_halo(s: &mut String, primitives: &[Primitive], radius: f32, color: &str, frame: &Frame) {
    let spread = |width: f32| {
        format!(
            "stroke=\"{color}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"",
            width + 2. * radius
        )
    };
    for p in primitives {
        match p {
            Primitive::Opacity { primitive, .. } => push_halo(
                s,
                std::slice::from_ref(primitive.as_ref()),
                radius,
                color,
                frame,
            ),
            Primitive::Path {
                commands,
                style,
                filled,
            } => {
                let fill = if *filled && style.fill.is_some() {
                    color
                } else {
                    "none"
                };
                let width = if style.width_pt > 0. {
                    style.width()
                } else {
                    0.
                };
                s.push_str(&format!(
                    "<path d=\"{}\" fill=\"{fill}\" {}/>",
                    path_data(commands),
                    spread(width)
                ));
            }
            Primitive::Line(a, b, width) => s.push_str(&format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" {}/>",
                a.x,
                a.y,
                b.x,
                b.y,
                spread(*width)
            )),
            Primitive::Polygon(points) => s.push_str(&format!(
                "<polygon points=\"{}\" fill=\"{color}\" {}/>",
                points
                    .iter()
                    .map(|p| format!("{},{}", p.x, p.y))
                    .collect::<Vec<_>>()
                    .join(" "),
                spread(0.)
            )),
            Primitive::Text {
                position,
                text,
                size,
                style,
                ..
            } => push_text(
                s,
                *position,
                text,
                *size,
                style,
                &format!("fill=\"{color}\" {}", spread(0.)),
                frame,
            ),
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
mod tests {
    use super::render_part;
    use crate::{
        document::Point,
        scene::{Outline, Primitive},
    };

    fn shaded_quad_svg(cap: Vec<Point>) -> String {
        render_part(
            vec![Primitive::ShadedQuad {
                corners: [
                    Point::new(1., 2.),
                    Point::new(9., 2.),
                    Point::new(9., 6.),
                    Point::new(1., 6.),
                ],
                cap,
                from: Point::new(5., 2.),
                to: Point::new(5., 6.),
                stops: vec![(0., [10, 20, 30]), (1., [40, 50, 60])],
                outline: Some(Outline {
                    color: [70, 80, 90],
                    alpha: 0.75,
                    width: 0.5,
                }),
            }],
            Point::new(-3., 0.),
            Point::new(12., 8.),
        )
    }

    #[test]
    fn shaded_quad_cap_extends_fill_and_outlines_the_exposed_end() {
        let svg = shaded_quad_svg(vec![
            Point::new(-1., 5.),
            Point::new(-2., 4.),
            Point::new(-1., 3.),
        ]);
        assert_eq!(
            svg,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3 0 15 8" width="15" height="8">"#,
                r#"<defs><linearGradient id="reshiki-3d-1" gradientUnits="userSpaceOnUse" x1="5" y1="2" x2="5" y2="6">"#,
                r#"<stop offset="0" stop-color="rgb(10,20,30)"/><stop offset="1" stop-color="rgb(40,50,60)"/>"#,
                r#"</linearGradient></defs>"#,
                r#"<polygon points="1,2 9,2 9,6 1,6 -1,5 -2,4 -1,3" fill="url(#reshiki-3d-1)"/>"#,
                r#"<path d="M9 6 L1 6 L-1 5 L-2 4 L-1 3 L1 2 L9 2" fill="none" stroke-linejoin="round" stroke="rgb(70,80,90)" stroke-opacity="0.75" stroke-width="0.5"/>"#,
                "</svg>",
            )
        );
    }

    #[test]
    fn shaded_quad_without_cap_keeps_the_existing_svg_markup() {
        let svg = shaded_quad_svg(Vec::new());
        assert_eq!(
            svg,
            concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-3 0 15 8" width="15" height="8">"#,
                r#"<defs><linearGradient id="reshiki-3d-1" gradientUnits="userSpaceOnUse" x1="5" y1="2" x2="5" y2="6">"#,
                r#"<stop offset="0" stop-color="rgb(10,20,30)"/><stop offset="1" stop-color="rgb(40,50,60)"/>"#,
                r#"</linearGradient></defs>"#,
                r#"<polygon points="1,2 9,2 9,6 1,6" fill="url(#reshiki-3d-1)"/>"#,
                r#"<path d="M1 2 L9 2 M1 6 L9 6" fill="none" stroke="rgb(70,80,90)" stroke-opacity="0.75" stroke-width="0.5"/>"#,
                "</svg>",
            )
        );
    }

    #[test]
    fn shaded_polygon_outlines_only_the_long_sides() {
        let svg = |outline| {
            render_part(
                vec![Primitive::ShadedPolygon {
                    points: vec![
                        Point::new(9., 2.),
                        Point::new(2., 2.),
                        Point::new(1., 4.),
                        Point::new(2., 6.),
                        Point::new(9., 6.),
                    ],
                    from: Point::new(9., 2.),
                    to: Point::new(9., 6.),
                    stops: vec![(0., [10, 20, 30]), (1., [40, 50, 60])],
                    outline,
                }],
                Point::new(0., 0.),
                Point::new(12., 8.),
            )
        };
        let defs = concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 8" width="12" height="8">"#,
            r#"<defs><linearGradient id="reshiki-3d-1" gradientUnits="userSpaceOnUse" x1="9" y1="2" x2="9" y2="6">"#,
            r#"<stop offset="0" stop-color="rgb(10,20,30)"/><stop offset="1" stop-color="rgb(40,50,60)"/>"#,
            r#"</linearGradient></defs>"#,
        );
        let fill = r#"<polygon points="9,2 2,2 1,4 2,6 9,6" fill="url(#reshiki-3d-1)"/>"#;
        assert_eq!(svg(None), format!("{defs}{fill}</svg>"));
        let sides = r#"<path d="M2 2 L9 2 M2 6 L9 6" fill="none" stroke="rgb(70,80,90)" stroke-opacity="0.75" stroke-width="0.5"/>"#;
        assert_eq!(
            svg(Some(Outline {
                color: [70, 80, 90],
                alpha: 0.75,
                width: 0.5,
            })),
            format!("{defs}{sides}{fill}</svg>")
        );
    }
}
