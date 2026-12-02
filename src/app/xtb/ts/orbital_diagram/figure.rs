//! The orbital correlation diagram as editable pen paths and text, linked to its path result.
// Frame, level and track indices come from a diagram that passed
// `WalshDiagram::validate` (saved files) or was built consistently by the worker.
#![allow(clippy::indexing_slicing)]
use super::{Plot, View};
use crate::app::xtb::vibrations::figure::annotation;
use reshiki::document::{Annotation, Document, Point};
use reshiki::graphics::{
    Graphic, GraphicStyle, Journal, LinePattern, OrbitalPathLink, PathCommand,
};
use reshiki::grouping::Group;
use reshiki::palette::{Color, Hue, Row};
use reshiki::qcdata::walsh::CrossingKind;
use reshiki::typography::{TextFormat, TextStyle, layout};

const WIDTH_PT: f32 = 234.;
const HEIGHT_PT: f32 = 190.;
const PAD_PT: f32 = 4.;
const VERTICAL: f32 = -90.;

#[derive(Debug)]
pub(crate) struct Figure {
    pub graphics: Vec<Graphic>,
    pub annotations: Vec<Annotation>,
    pub group: Group,
}

impl Figure {
    pub(crate) fn add_to(self, doc: &mut Document) {
        doc.graphics.extend(self.graphics);
        doc.annotations.extend(self.annotations);
        doc.groups.push(self.group);
    }
}

/// Keep the part of a segment inside the energy window (Liang–Barsky in one axis).
fn clip(a: (f32, f64), b: (f32, f64), (lo, hi): (f64, f64)) -> Option<[(f32, f64); 2]> {
    let (mut t0, mut t1) = (0_f64, 1_f64);
    let d = b.1 - a.1;
    for (p, q) in [(-d, a.1 - lo), (d, hi - a.1)] {
        if p == 0. {
            if q < 0. {
                return None;
            }
        } else if p < 0. {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    let at = |t: f64| (a.0 + (b.0 - a.0) * t as f32, a.1 + d * t);
    (t0 <= t1).then(|| [at(t0), at(t1)])
}

pub(crate) fn build(
    doc: &Document,
    plot: &Plot,
    view: &View,
    (result, attachment): (String, u64),
    at: Point,
) -> Figure {
    let drawing = &doc.drawing_style;
    let pt = |points| drawing.world(points);
    let (family, label_size, tick_size, line_width) = Journal::for_style(drawing).metrics();
    let format = |size_pt| TextFormat {
        style: TextStyle {
            family: family.into(),
            size_pt,
            ..Default::default()
        },
        ..Default::default()
    };
    let (tick_format, label_format) = (format(tick_size), format(label_size));
    let range = view.range.unwrap_or_else(|| plot.all_range());
    let (_, _, ticks) = crate::app::energy_plot::scale::nice_scale(range.0, range.1);
    let ticks: Vec<_> = ticks
        .into_iter()
        .filter(|t| (range.0..=range.1).contains(t))
        .map(|t| (t, format!("{t:.1}").replace('-', "−")))
        .collect();
    let y_title = "E (eV)";
    let title_height = layout(y_title, &label_format).height;
    let tick_height = layout("0", &tick_format).height;
    let widest = ticks
        .iter()
        .map(|(_, text)| layout(text, &tick_format).width)
        .fold(0., f32::max);
    let legend: Vec<_> = [(view.selected, Hue::Blue), (view.pinned, Hue::Amber)]
        .into_iter()
        .filter_map(|(id, hue)| Some((plot.track_name(id?), id?, hue)))
        .collect();
    let (width, height, pad) = (pt(WIDTH_PT), pt(HEIGHT_PT), pt(PAD_PT));
    let left = pad + title_height + widest + pt(6.);
    let right = width - pad;
    let top = pad + pt(2.);
    let legend_row = tick_height * 1.3;
    let bottom = height - pad - legend_row * legend.len() as f32 - tick_height - pt(3.);
    let x = |coordinate: f64| {
        left + ((coordinate - plot.span.0) / (plot.span.1 - plot.span.0)) as f32 * (right - left)
    };
    let y =
        |energy: f64| bottom - ((energy - range.0) / (range.1 - range.0)) as f32 * (bottom - top);
    let p = Point::new;

    let first_id = doc.next_id();
    let mut next_id = first_id;
    let mut id = || {
        next_id += 1;
        next_id - 1
    };
    let style = |stroke, width_pt, pattern| GraphicStyle {
        stroke,
        width_pt,
        pattern,
        ..Default::default()
    };
    let pen = |id: u64, commands: Vec<PathCommand>, style: GraphicStyle| {
        let mut g = Graphic::pen_curve(id, p(0., 0.), p(1., 0.), style);
        g.path = commands;
        g.node_types.clear();
        g
    };
    // Polylines in (x, energy), clipped to the window and joined where they touch.
    let polylines = |lines: &mut dyn Iterator<Item = Vec<(f32, f64)>>| {
        let mut commands = vec![];
        for line in lines {
            let mut end: Option<Point> = None;
            for w in line.windows(2) {
                let Some([a, b]) = clip(w[0], w[1], range) else {
                    end = None;
                    continue;
                };
                let (a, b) = (p(a.0, y(a.1)), p(b.0, y(b.1)));
                if end != Some(a) {
                    commands.push(PathCommand::Move(a));
                }
                commands.push(PathCommand::Line(b));
                end = Some(b);
            }
        }
        commands
    };
    let samples = plot.samples();
    let xs: Vec<_> = (0..samples).map(|k| x(plot.coordinate(k))).collect();
    let mut graphics = vec![];

    // The frame carries the link to its path result.
    let mut frame = pen(
        id(),
        vec![
            PathCommand::Move(p(left, top)),
            PathCommand::Line(p(right, top)),
            PathCommand::Line(p(right, bottom)),
            PathCommand::Line(p(left, bottom)),
            PathCommand::Close,
        ],
        style(Color::Ink, line_width, LinePattern::Solid),
    );
    frame.orbital_path = Some(Box::new(OrbitalPathLink { result, attachment }));
    graphics.push(frame);

    if let Some(homo) = plot.homo(0).filter(|&h| h + 1 < plot.levels()) {
        let clamp = |e: f64| y(e.clamp(range.0, range.1));
        let rank = |k| plot.homo(k).unwrap_or(homo);
        let mut band: Vec<_> = (0..samples)
            .map(|k| PathCommand::Line(p(xs[k], clamp(plot.energy(k, rank(k))))))
            .collect();
        band.extend((0..samples).rev().map(|k| {
            let lumo = (rank(k) + 1).min(plot.levels() - 1);
            PathCommand::Line(p(xs[k], clamp(plot.energy(k, lumo))))
        }));
        if let Some(&PathCommand::Line(first)) = band.first() {
            band[0] = PathCommand::Move(first);
        }
        band.push(PathCommand::Close);
        graphics.push(pen(
            id(),
            band,
            GraphicStyle {
                fill: Some(Color::Palette(Hue::Blue, Row::Tint)),
                width_pt: 0.,
                ..Default::default()
            },
        ));
    }
    // Energy order, split where a level changes occupancy.
    for (occupied, color, width) in [
        (false, Color::Custom([150, 150, 150]), line_width * 0.7),
        (true, Color::Ink, line_width),
    ] {
        let mut lines = (0..plot.levels()).flat_map(|rank| {
            let mut runs: Vec<Vec<_>> = vec![];
            for k in 1..samples {
                if plot.occupied(k - 1, rank) != occupied {
                    continue;
                }
                let a = (xs[k - 1], plot.energy(k - 1, rank));
                let b = (xs[k], plot.energy(k, rank));
                match runs.last_mut() {
                    Some(run) if run.last() == Some(&a) => run.push(b),
                    _ => runs.push(vec![a, b]),
                }
            }
            runs
        });
        let commands = polylines(&mut lines);
        if !commands.is_empty() {
            graphics.push(pen(id(), commands, style(color, width, LinePattern::Solid)));
        }
    }
    let track_line = |track: usize| -> Vec<_> {
        let track = &plot.diagram.tracks[track];
        (0..samples)
            .map(|k| (xs[k], plot.track_energy(track, k)))
            .collect()
    };
    let mut character = plot.tracks().flat_map(|(_, track)| {
        (1..samples)
            .filter(|&k| track.levels[k - 1] != track.levels[k])
            .map(|k| {
                vec![
                    (xs[k - 1], plot.track_energy(track, k - 1)),
                    (xs[k], plot.track_energy(track, k)),
                ]
            })
            .collect::<Vec<_>>()
    });
    let commands = polylines(&mut character);
    if !commands.is_empty() {
        graphics.push(pen(
            id(),
            commands,
            style(
                Color::Palette(Hue::Blue, Row::Strong),
                line_width * 0.6,
                LinePattern::Dashed,
            ),
        ));
    }
    for &(_, track, hue) in legend.iter().rev() {
        let commands = polylines(&mut std::iter::once(track_line(track)));
        if !commands.is_empty() {
            graphics.push(pen(
                id(),
                commands,
                style(
                    Color::Palette(hue, Row::Strong),
                    line_width * 2.,
                    LinePattern::Solid,
                ),
            ));
        }
    }
    let r = pt(3.);
    for (pattern, kind) in [
        (LinePattern::Solid, CrossingKind::AvoidedCandidate),
        (LinePattern::Dotted, CrossingKind::UnresolvedExchange),
    ] {
        let mut commands = vec![];
        for i in plot
            .crossings()
            .filter(|&i| plot.diagram.crossings[i].kind == kind)
        {
            let (c, e) = plot.crossing_point(i);
            if !(range.0..=range.1).contains(&e) {
                continue;
            }
            let (cx, cy) = (x(c), y(e));
            // Four cubic quarter arcs.
            let k = r * 0.552_284_8;
            commands.extend([
                PathCommand::Move(p(cx + r, cy)),
                PathCommand::Cubic(p(cx + r, cy + k), p(cx + k, cy + r), p(cx, cy + r)),
                PathCommand::Cubic(p(cx - k, cy + r), p(cx - r, cy + k), p(cx - r, cy)),
                PathCommand::Cubic(p(cx - r, cy - k), p(cx - k, cy - r), p(cx, cy - r)),
                PathCommand::Cubic(p(cx + k, cy - r), p(cx + r, cy - k), p(cx + r, cy)),
                PathCommand::Close,
            ]);
        }
        if !commands.is_empty() {
            graphics.push(pen(
                id(),
                commands,
                style(Color::Palette(Hue::Amber, Row::Strong), line_width, pattern),
            ));
        }
    }
    let mut ticks_path = vec![];
    for (tick, _) in &ticks {
        ticks_path.push(PathCommand::Move(p(left, y(*tick))));
        ticks_path.push(PathCommand::Line(p(left + pt(3.), y(*tick))));
    }
    if !ticks_path.is_empty() {
        graphics.push(pen(
            id(),
            ticks_path,
            style(Color::Ink, line_width, LinePattern::Solid),
        ));
    }

    let mut annotations = vec![];
    for (tick, text) in ticks {
        let w = layout(&text, &tick_format).width;
        annotations.push(annotation(
            id(),
            text,
            tick_format.clone(),
            p(left - pt(2.5) - w / 2., y(tick)),
            0.,
        ));
    }
    annotations.push(annotation(
        id(),
        y_title.into(),
        label_format.clone(),
        p(pad + title_height / 2., (top + bottom) / 2.),
        VERTICAL,
    ));
    let ends = [plot.ends[0], "TS‡", plot.ends[1]];
    let row_y = bottom + pt(2.) + tick_height / 2.;
    for (text, cx) in ends.into_iter().zip([left, x(0.), right]) {
        let w = layout(text, &tick_format).width;
        let cx = cx.clamp(left + w / 2., right - w / 2.);
        annotations.push(annotation(
            id(),
            text.into(),
            tick_format.clone(),
            p(cx, row_y),
            0.,
        ));
    }
    for (i, (name, track, hue)) in legend.into_iter().enumerate() {
        let cy = row_y + tick_height + legend_row * i as f32;
        graphics.push(pen(
            id(),
            vec![
                PathCommand::Move(p(left, cy)),
                PathCommand::Line(p(left + pt(10.), cy)),
            ],
            style(
                Color::Palette(hue, Row::Strong),
                line_width * 2.,
                LinePattern::Solid,
            ),
        ));
        let text = format!("{name} · {}", plot.occupancy_word(track));
        let w = layout(&text, &tick_format).width;
        annotations.push(annotation(
            id(),
            text,
            tick_format.clone(),
            p(left + pt(13.) + w / 2., cy),
            0.,
        ));
    }

    for g in &mut graphics {
        g.origin = g.origin.offset(at.x, at.y);
    }
    for a in &mut annotations {
        a.position = a.position.offset(at.x, at.y);
    }
    let group_id = id();
    Figure {
        graphics,
        annotations,
        group: Group {
            id: group_id,
            members: (first_id..group_id).collect(),
            integral: false,
            layout: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn clipping_keeps_the_part_of_a_segment_inside_the_window() {
        assert_eq!(
            clip((0., 0.), (1., 2.), (0.5, 1.)),
            Some([(0.25, 0.5), (0.5, 1.)])
        );
        assert_eq!(clip((0., 3.), (1., 4.), (0., 1.)), None);
        assert_eq!(
            clip((0., 0.5), (1., 0.5), (0., 1.)),
            Some([(0., 0.5), (1., 0.5)])
        );
    }
}
