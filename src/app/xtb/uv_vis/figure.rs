//! A UV-Vis spectrum built from editable drawing objects: a boxed plot with
//! ε on the left axis, oscillator strength on the right and the curve's
//! pen path carrying the figure's parameters.
use super::plot::{Axis, Plot, tick_text};
use crate::app::xtb::vibrations::figure::{Figure, annotation};
use reshiki::document::{Annotation, Document, Point};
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

fn line(id: u64, start: Point, end: Point, width_pt: f32) -> Graphic {
    Graphic::dragged(
        id,
        GraphicKind::Line,
        start,
        end,
        GraphicStyle {
            width_pt,
            ..Default::default()
        },
        BracketSides::Both,
        false,
    )
}

/// The same journal typography, plot area and editable ticks for spectra and contact plots.
pub(crate) struct PlotFrame {
    pub graphics: Vec<Graphic>,
    pub annotations: Vec<Annotation>,
    left: f32,
    right: f32,
    top: f32,
    base: f32,
    pub line_width: f32,
}

impl PlotFrame {
    pub fn point(&self, x: f64, y: f64) -> Point {
        Point::new(
            self.left + (self.right - self.left) * x as f32,
            self.base - (self.base - self.top) * y.clamp(0., 1.) as f32,
        )
    }
}

pub(crate) fn boxed_axes(
    doc: &Document,
    axis: &Axis,
    title: &[(&str, bool)],
    secondary: Option<(&Axis, &str)>,
    x_title: &str,
    ticks: impl Iterator<Item = (f64, String)>,
    id: &mut impl FnMut() -> u64,
) -> PlotFrame {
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

    let (y_title, y_format) = styled(title, &label_format);
    let (x_title, x_format) = styled(&[(x_title, false)], &label_format);
    let title_height = layout(&y_title, &y_format).height;
    let tick_height = layout("0", &tick_format).height;
    let widest = |axis: &Axis| {
        axis.ticks
            .iter()
            .map(|&v| layout(&tick_text(v, axis.step), &tick_format).width)
            .fold(0., f32::max)
    };
    let left = pad + title_height + widest(axis) + pt(7.);
    let right =
        width - pad - secondary.map_or(pt(12.), |(axis, _)| title_height + widest(axis) + pt(7.));
    let x_title_y = height - pad - title_height;
    // Outward x ticks: inward ones would read as extra sticks.
    let base = x_title_y - pt(2.5) - tick_height - pt(2.) - major;
    let top = pad + stroke + tick_height / 2.;
    let mut frame = PlotFrame {
        graphics: Vec::new(),
        annotations: Vec::new(),
        left,
        right,
        top,
        base,
        line_width,
    };
    let p = Point::new;

    for (a, b) in [
        (p(left, base), p(right, base)),
        (p(left, top), p(right, top)),
        (p(left, top), p(left, base)),
        (p(right, top), p(right, base)),
    ] {
        frame.graphics.push(line(id(), a, b, line_width));
    }
    for (fraction, text) in ticks {
        let tick_x = frame.point(fraction, 0.).x;
        frame.graphics.push(line(
            id(),
            p(tick_x, base),
            p(tick_x, base + major),
            line_width,
        ));
        frame.annotations.push(annotation(
            id(),
            text,
            tick_format.clone(),
            p(tick_x, base + major + pt(2.) + tick_height / 2.),
            0.,
        ));
    }
    for (axis, at_left) in
        std::iter::once((axis, true)).chain(secondary.map(|(axis, _)| (axis, false)))
    {
        for &value in &axis.ticks {
            let tick_y = frame.point(0., value / axis.max).y;
            let (edge, inward) = if at_left {
                (left, left + major)
            } else {
                (right, right - major)
            };
            frame
                .graphics
                .push(line(id(), p(edge, tick_y), p(inward, tick_y), line_width));
            let text = tick_text(value, axis.step);
            let half = layout(&text, &tick_format).width / 2.;
            let centre = if at_left {
                edge - pt(3.) - half
            } else {
                edge + pt(3.) + half
            };
            frame.annotations.push(annotation(
                id(),
                text,
                tick_format.clone(),
                p(centre, tick_y),
                0.,
            ));
        }
    }
    let middle = (top + base) / 2.;
    frame.annotations.push(annotation(
        id(),
        y_title,
        y_format,
        p(pad + title_height / 2., middle),
        VERTICAL,
    ));
    if let Some((_, title)) = secondary {
        frame.annotations.push(annotation(
            id(),
            title.into(),
            label_format,
            p(width - pad - title_height / 2., middle),
            VERTICAL,
        ));
    }
    frame.annotations.push(annotation(
        id(),
        x_title,
        x_format,
        p((left + right) / 2., x_title_y + title_height / 2.),
        0.,
    ));
    frame
}

pub(crate) fn spectrum(doc: &Document, figure: &UvFigure, at: Point) -> Figure {
    let plot = Plot::new(figure);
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
    let first_id = doc.next_id();
    let mut next_id = first_id;
    let mut id = || {
        let id = next_id;
        next_id = next_id.saturating_add(1);
        id
    };
    let curve_id = id();
    let ticks = plot
        .x_ticks
        .iter()
        .map(|&v| (plot.fraction(v), tick_text(v, plot.x_step)));
    let mut frame = boxed_axes(
        doc,
        &plot.eps,
        &eps_parts,
        Some((&plot.f, "Oscillator strength")),
        plot.x_title(),
        ticks,
        &mut id,
    );
    let style = GraphicStyle {
        width_pt: frame.line_width,
        ..Default::default()
    };
    let mut curve = Graphic::pen_curve(curve_id, frame.point(0., 0.), frame.point(1., 0.), style);
    curve.path = plot
        .curve
        .iter()
        .enumerate()
        .map(|(i, &[value, eps])| {
            let point = frame.point(plot.fraction(value), plot.eps_fraction(eps));
            if i == 0 {
                PathCommand::Move(point)
            } else {
                PathCommand::Line(point)
            }
        })
        .collect();
    curve.node_types.clear();
    curve.uv = Some(Box::new(figure.clone()));
    frame.graphics.insert(0, curve);
    // Sticks sit on the baseline, measured on the right axis.
    // A stick too short to see would be a zero-length line.
    for &(value, f, _) in &plot.sticks {
        let x = plot.fraction(value);
        let start = frame.point(x, 0.);
        let tip = frame.point(x, plot.f_fraction(f));
        if start.y - tip.y >= doc.drawing_style.world(0.2) {
            frame
                .graphics
                .push(line(id(), start, tip, frame.line_width));
        }
    }
    let PlotFrame {
        mut graphics,
        mut annotations,
        ..
    } = frame;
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
