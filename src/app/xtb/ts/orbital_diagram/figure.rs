//! The orbital correlation diagram as editable pen paths and text, linked to its path result.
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

/// The HOMO–LUMO band inside the energy window, as closed (x, energy) outlines.
/// `edges` holds (x, HOMO, LUMO) per sample. New vertices go where either edge
/// meets the window, so the outline follows the band exactly between samples.
fn gap_band(edges: &[(f32, f64, f64)], (lo, hi): (f64, f64)) -> Vec<Vec<(f32, f64)>> {
    let mut points = vec![];
    for (i, &a) in edges.iter().enumerate() {
        points.push(a);
        let Some(&b) = edges.get(i + 1) else {
            continue;
        };
        // Each cut is (t, edge curve, window bound). The cut curve takes the bound
        // exactly, so rounding never moves it outside the window.
        let mut cuts: Vec<(f64, bool, f64)> = [(a.1, b.1, false), (a.2, b.2, true)]
            .into_iter()
            .flat_map(|(from, to, lumo)| {
                [lo, hi]
                    .into_iter()
                    .filter(move |edge| (from - edge) * (to - edge) < 0.)
                    .map(move |edge| ((edge - from) / (to - from), lumo, edge))
            })
            .collect();
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        points.extend(cuts.into_iter().map(|(t, lumo, edge)| {
            let homo = a.1 + (b.1 - a.1) * t;
            let other = a.2 + (b.2 - a.2) * t;
            (
                a.0 + (b.0 - a.0) * t as f32,
                if lumo { homo } else { edge },
                if lumo { edge } else { other },
            )
        }));
    }
    let mut polygons = vec![];
    let mut run: Vec<(f32, f64, f64)> = vec![];
    for (x, homo, lumo) in points {
        let (lower, upper) = (homo.max(lo), lumo.min(hi));
        if upper >= lower {
            run.push((x, lower, upper));
        } else {
            polygons.push(std::mem::take(&mut run));
        }
    }
    polygons.push(run);
    polygons
        .into_iter()
        .filter(|run| run.len() > 1)
        .map(|run| {
            let lower = run.iter().map(|&(x, lower, _)| (x, lower));
            let upper = run.iter().rev().map(|&(x, _, upper)| (x, upper));
            lower.chain(upper).collect()
        })
        .collect()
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
    let y_title = if plot.unrestricted() {
        "E (eV), α"
    } else {
        "E (eV)"
    };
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
                let &[a, b] = w else { continue };
                let Some([a, b]) = clip(a, b, range) else {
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
        let edges: Vec<_> = (0..samples)
            .map(|k| {
                let rank = plot.homo(k).unwrap_or(homo);
                let lumo = (rank + 1).min(plot.levels() - 1);
                (
                    x(plot.coordinate(k)),
                    plot.energy(k, rank),
                    plot.energy(k, lumo),
                )
            })
            .collect();
        let mut band = vec![];
        for polygon in gap_band(&edges, range) {
            for (i, &(px, e)) in polygon.iter().enumerate() {
                let point = p(px, y(e));
                band.push(if i == 0 {
                    PathCommand::Move(point)
                } else {
                    PathCommand::Line(point)
                });
            }
            band.push(PathCommand::Close);
        }
        if !band.is_empty() {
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
                let a = (x(plot.coordinate(k - 1)), plot.energy(k - 1, rank));
                let b = (x(plot.coordinate(k)), plot.energy(k, rank));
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
        let track = plot.track(track);
        (0..samples)
            .map(|k| (x(plot.coordinate(k)), plot.track_energy(track, k)))
            .collect()
    };
    let mut character = plot.tracks().flat_map(|(_, track)| {
        (1..samples)
            .filter(|&k| plot.level(track, k - 1) != plot.level(track, k))
            .map(|k| {
                vec![
                    (x(plot.coordinate(k - 1)), plot.track_energy(track, k - 1)),
                    (x(plot.coordinate(k)), plot.track_energy(track, k)),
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
    // ChemDraw has no dotted lines: an unresolved swap gets a thin dashed ring.
    for (pattern, width, kind) in [
        (
            LinePattern::Solid,
            line_width,
            CrossingKind::AvoidedCandidate,
        ),
        (
            LinePattern::Dashed,
            line_width * 0.7,
            CrossingKind::UnresolvedExchange,
        ),
    ] {
        let mut commands = vec![];
        for i in plot.crossings().filter(|&i| plot.crossing(i).kind == kind) {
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
                style(Color::Palette(Hue::Amber, Row::Strong), width, pattern),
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
    let ends = plot.axis_labels();
    let row_y = bottom + pt(2.) + tick_height / 2.;
    for (text, cx) in
        ends.iter()
            .map(String::as_str)
            .zip([left, x(plot.coordinate(plot.ts)), right])
    {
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
    use super::{clip, gap_band};

    #[test]
    fn the_gap_band_is_cut_where_its_edges_meet_the_window() {
        // The LUMO leaves the window halfway; the HOMO is above it at the end.
        let band = gap_band(&[(0., -1., 1.), (1., -1., 3.), (2., 2.5, 4.)], (-2., 2.));
        assert_eq!(
            band,
            [vec![
                (0., -1.),
                (0.5, -1.),
                (1., -1.),
                (1.8571429, 2.),
                (1.8571429, 2.),
                (1., 2.),
                (0.5, 2.),
                (0., 1.),
            ]]
        );
        assert!(gap_band(&[(0., 3., 4.), (1., 3., 4.)], (-2., 2.)).is_empty());
    }

    #[test]
    fn an_edge_meeting_the_window_lands_exactly_on_it() {
        // Interpolating the HOMO at its own cut gives hi + 1 ulp. The band must
        // still reach that cut instead of ending at the earlier LUMO cut.
        let (homo, lumo) = (
            [-13.978701653569583, -3.543143063308616],
            [-13.140876123589113, -2.681218386409687],
        );
        let window = (-10.986406139597843, -7.060379836271067);
        let band = gap_band(&[(0., homo[0], lumo[0]), (1., homo[1], lumo[1])], window);
        let [polygon] = band.as_slice() else {
            panic!("{band:?}")
        };
        let end = ((window.1 - homo[0]) / (homo[1] - homo[0])) as f32;
        assert!(
            polygon
                .iter()
                .any(|&(x, e)| (x - end).abs() < 1e-6 && e == window.1),
            "{polygon:?}"
        );
    }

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
