//! A UV-Vis spectrum built from editable drawing objects: a boxed plot with
//! ε on the left axis, oscillator strength on the right and the curve's
//! pen path carrying the figure's parameters.
use super::plot::{Plot, tick_text};
use crate::app::xtb::vibrations::figure::{Figure, annotation};
use reshiki::document::{Document, Point};
use reshiki::graphics::{
    BracketSides, Columns, Graphic, GraphicKind, GraphicStyle, Journal, PathCommand, UvFigure,
};
use reshiki::grouping::Group;
use reshiki::typography::{Script, TextFormat, TextSpan, TextStyle, layout};

const VERTICAL: f32 = -90.;
// The ordinary SVG scene extends four points past the marks on each side.
const PAD_PT: f32 = 4.;

/// A title whose parts marked `true` are superscript.
fn styled(parts: &[(&str, bool)], format: &TextFormat) -> (String, TextFormat) {
    let mut text = String::new();
    let mut format = format.clone();
    for &(part, superscript) in parts {
        let start = text.len();
        text.push_str(part);
        if superscript {
            format.spans.push(TextSpan {
                start,
                end: text.len(),
                style: TextStyle {
                    script: Script::Superscript,
                    ..format.style.clone()
                },
            });
        }
    }
    (text, format)
}

pub(crate) fn spectrum(doc: &Document, figure: &UvFigure, at: Point) -> Figure {
    let plot = Plot::new(figure, super::FIGURE_SAMPLES);
    let drawing = &doc.drawing_style;
    let pt = |points| drawing.world(points);
    let (family, label_size, tick_size, line_width) = Journal::for_style(drawing).metrics();
    let text_format = |size_pt| TextFormat {
        style: TextStyle {
            family: family.into(),
            size_pt,
            ..Default::default()
        },
        ..Default::default()
    };
    let tick_format = text_format(tick_size);
    let label_format = text_format(label_size);
    let (width_pt, height_pt) = Columns::One.size_pt();
    let (width, height) = (pt(width_pt), pt(height_pt));
    let pad = pt(PAD_PT);
    let stroke = pt(line_width) / 2.;
    let major = pt(3.2);

    let power = plot.eps_power.to_string();
    let eps_parts: Vec<(&str, bool)> = if plot.eps_power == 0 {
        vec![
            ("ε (M", false),
            ("−1", true),
            (" cm", false),
            ("−1", true),
            (")", false),
        ]
    } else {
        vec![
            ("ε (10", false),
            (&power, true),
            (" M", false),
            ("−1", true),
            (" cm", false),
            ("−1", true),
            (")", false),
        ]
    };
    let (eps_title, eps_format) = styled(&eps_parts, &label_format);
    let (f_title, f_format) = styled(&[("Oscillator strength", false)], &label_format);
    let (x_title, x_format) = styled(&[(plot.x_title(), false)], &label_format);
    let title_height = layout(&eps_title, &eps_format).height;
    let tick_height = layout("0", &tick_format).height;
    let widest = |axis: &super::plot::Axis| {
        axis.ticks
            .iter()
            .map(|&v| layout(&tick_text(v, axis.step), &tick_format).width)
            .fold(0., f32::max)
    };
    let left = pad + title_height + widest(&plot.eps) + pt(7.);
    let right = width - pad - title_height - widest(&plot.f) - pt(7.);
    let x_title_y = height - pad - title_height;
    // Outward x ticks: inward ones would read as extra sticks.
    let base = x_title_y - pt(2.5) - tick_height - pt(2.) - major;
    let top = pad + stroke + tick_height / 2.;
    let plot_width = right - left;
    let plot_height = base - top;
    let x = |value: f64| left + plot_width * plot.fraction(value) as f32;
    let y = |fraction: f64| base - plot_height * fraction.clamp(0., 1.) as f32;

    let first_id = doc.next_id();
    let mut next_id = first_id;
    let mut id = || {
        let id = next_id;
        next_id = next_id.saturating_add(1);
        id
    };
    let style = GraphicStyle {
        width_pt: line_width,
        ..Default::default()
    };
    let mut curve = Graphic::pen_curve(
        id(),
        Point::new(left, base),
        Point::new(right, base),
        style.clone(),
    );
    curve.path = plot
        .curve
        .iter()
        .enumerate()
        .map(|(i, &[value, eps])| {
            let point = Point::new(x(value), y(plot.eps_fraction(eps)));
            if i == 0 {
                PathCommand::Move(point)
            } else {
                PathCommand::Line(point)
            }
        })
        .collect();
    curve.node_types.clear();
    curve.uv = Some(Box::new(figure.clone()));
    let line = |id, start, end, width_pt| {
        Graphic::dragged(
            id,
            GraphicKind::Line,
            start,
            end,
            GraphicStyle {
                width_pt,
                ..style.clone()
            },
            BracketSides::Both,
            false,
        )
    };
    let p = Point::new;
    let mut graphics = vec![curve];
    let mut annotations = Vec::new();
    for (a, b) in [
        (p(left, base), p(right, base)),
        (p(left, top), p(right, top)),
        (p(left, top), p(left, base)),
        (p(right, top), p(right, base)),
    ] {
        graphics.push(line(id(), a, b, line_width));
    }
    for &value in &plot.x_ticks {
        let tick_x = x(value);
        graphics.push(line(
            id(),
            p(tick_x, base),
            p(tick_x, base + major),
            line_width,
        ));
        annotations.push(annotation(
            id(),
            tick_text(value, plot.x_step),
            tick_format.clone(),
            p(tick_x, base + major + pt(2.) + tick_height / 2.),
            0.,
        ));
    }
    for (axis, at_left) in [(&plot.eps, true), (&plot.f, false)] {
        for &value in &axis.ticks {
            let tick_y = y(value / axis.max);
            let (edge, inward) = if at_left {
                (left, left + major)
            } else {
                (right, right - major)
            };
            graphics.push(line(id(), p(edge, tick_y), p(inward, tick_y), line_width));
            let text = tick_text(value, axis.step);
            let half = layout(&text, &tick_format).width / 2.;
            let centre = if at_left {
                edge - pt(3.) - half
            } else {
                edge + pt(3.) + half
            };
            annotations.push(annotation(
                id(),
                text,
                tick_format.clone(),
                p(centre, tick_y),
                0.,
            ));
        }
    }
    let middle = (top + base) / 2.;
    annotations.push(annotation(
        id(),
        eps_title,
        eps_format,
        p(pad + title_height / 2., middle),
        VERTICAL,
    ));
    annotations.push(annotation(
        id(),
        f_title,
        f_format,
        p(width - pad - title_height / 2., middle),
        VERTICAL,
    ));
    annotations.push(annotation(
        id(),
        x_title,
        x_format,
        p((left + right) / 2., x_title_y + title_height / 2.),
        0.,
    ));
    // Sticks sit on the baseline, measured on the right axis.
    // A stick too short to see would be a zero-length line.
    for &(value, f, _) in &plot.sticks {
        let (stick_x, tip) = (x(value), y(plot.f_fraction(f)));
        if base - tip >= pt(0.2) {
            graphics.push(line(id(), p(stick_x, base), p(stick_x, tip), line_width));
        }
    }

    for graphic in &mut graphics {
        graphic.origin = graphic.origin.offset(at.x, at.y);
    }
    for annotation in &mut annotations {
        annotation.position = annotation.position.offset(at.x, at.y);
    }
    let group_id = id();
    if let Some(uv) = graphics
        .first_mut()
        .and_then(|curve| curve.uv.as_deref_mut())
    {
        uv.members = (first_id..group_id).collect();
    }
    Figure {
        graphics,
        annotations,
        group: Group {
            id: group_id,
            members: (first_id..group_id).collect(),
            integral: false,
            layout: None,
        },
        labelled_peaks: Vec::new(),
    }
}
