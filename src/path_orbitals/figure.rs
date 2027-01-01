//! The orbital correlation diagram as editable pen paths and text, linked to its path result.
use super::Plot;
use super::correlation as wh;
use super::symmetry::{self, Mark};
use crate::document::{Annotation, Document, Point};
use crate::graphics::{Graphic, GraphicStyle, Journal, LinePattern, OrbitalPathLink, PathCommand};
use crate::grouping::Group;
use crate::palette::{Color, Hue, Row};
use crate::qcdata::walsh::CrossingKind;
use crate::typography::{TextFormat, TextStyle, layout};

const WIDTH_PT: f32 = 234.;
const HEIGHT_PT: f32 = 190.;
const PAD_PT: f32 = 4.;
const VERTICAL: f32 = -90.;

#[derive(Debug)]
pub struct Figure {
    pub graphics: Vec<Graphic>,
    pub annotations: Vec<Annotation>,
    pub group: Group,
}

impl Figure {
    pub fn add_to(self, doc: &mut Document) {
        doc.graphics.extend(self.graphics);
        doc.annotations.extend(self.annotations);
        doc.groups.push(self.group);
    }
}

/// What the Path tab shows, as the figure draws it: the energy window (None fits the
/// view), the highlighted and pinned tracks, the promoted configuration and whether
/// the Woodward–Hoffmann correlation diagram replaces the line diagram.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub range: Option<(f64, f64)>,
    pub selected: Option<usize>,
    pub pinned: Option<usize>,
    pub light: bool,
    pub correlation: bool,
}

/// A text annotation centred on a point.
pub fn annotation(
    id: u64,
    text: String,
    format: TextFormat,
    centre: Point,
    angle: f32,
) -> Annotation {
    let (width, height) = {
        let measured = layout(&text, &format);
        (measured.width, measured.height)
    };
    Annotation {
        background: None,
        id,
        position: centre.offset(-width / 2., -height / 2.),
        text,
        format,
        angle,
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

/// A circle as four cubic quarter arcs.
fn ring(cx: f32, cy: f32, r: f32) -> [PathCommand; 6] {
    let p = Point::new;
    let k = r * 0.552_284_8;
    [
        PathCommand::Move(p(cx + r, cy)),
        PathCommand::Cubic(p(cx + r, cy + k), p(cx + k, cy + r), p(cx, cy + r)),
        PathCommand::Cubic(p(cx - k, cy + r), p(cx - r, cy + k), p(cx - r, cy)),
        PathCommand::Cubic(p(cx - r, cy - k), p(cx - k, cy - r), p(cx, cy - r)),
        PathCommand::Cubic(p(cx + k, cy - r), p(cx + r, cy - k), p(cx + r, cy)),
        PathCommand::Close,
    ]
}

/// Greedy word wrap to a measured width.
fn wrap(text: &str, format: &TextFormat, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        match lines.last_mut() {
            Some(line) if layout(&format!("{line} {word}"), format).width <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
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

/// The figure alone in a new document with `source`'s drawing style and themes, as the
/// Path tab's Export and `path-orbitals --svg` write it. The file holds no result, so
/// its frame links to none.
pub fn standalone(source: &Document, plot: &Plot, view: impl Into<Shown>) -> Document {
    let mut doc = Document {
        drawing_style: source.drawing_style.clone(),
        canvas_theme: source.canvas_theme,
        color_theme: source.color_theme,
        custom_theme: source.custom_theme.clone(),
        ..Default::default()
    };
    let mut figure = build(&doc, plot, view, (String::new(), 0), Point::default());
    for graphic in &mut figure.graphics {
        graphic.orbital_path = None;
    }
    figure.add_to(&mut doc);
    doc
}

pub fn build(
    doc: &Document,
    plot: &Plot,
    view: impl Into<Shown>,
    (result, attachment): (String, u64),
    at: Point,
) -> Figure {
    let view = &view.into();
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
    // Only a scan and the correlation view show a promoted configuration.
    let light = view.light && (plot.is_scan() || (view.correlation && plot.path_labels.is_some()));
    let range = view.range.unwrap_or_else(|| {
        view.correlation
            .then(|| plot.correlation_range(light))
            .flatten()
            .unwrap_or_else(|| plot.default_range())
    });
    let (_, _, ticks) = super::scale::nice_scale(range.0, range.1);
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
    // The correlation view draws its own diagram, with the verdict as its caption.
    let correlation = view.correlation.then(|| plot.correlation(light)).flatten();
    // It draws no highlights, so it keys none.
    let legend: Vec<_> = [(view.selected, Hue::Blue), (view.pinned, Hue::Amber)]
        .into_iter()
        .filter(|_| correlation.is_none())
        .filter_map(|(id, hue)| Some((plot.track_name(id?), id?, hue)))
        .collect();
    let (width, pad) = (pt(WIDTH_PT), pt(PAD_PT));
    let left = pad + title_height + widest + pt(6.);
    let right = width - pad;
    let top = pad + pt(2.);
    let legend_row = tick_height * 1.3;
    // Colored lines add their label key, and a scan its verdict or a path its
    // symmetry note, below the selection legend.
    let scan = plot.is_scan();
    let colored = plot.colored();
    let key = plot.legend().filter(|_| colored);
    let mut caption = vec![];
    if let Some(c) = &correlation {
        let verdict = plot.correlation_text(c, light);
        let (head, rest) = verdict.split_once(" · ").unwrap_or((&verdict, ""));
        caption.push(head.to_owned());
        caption.extend(wrap(rest, &tick_format, right - left));
        if let Some((_, meaning)) = &key {
            caption.extend(wrap(meaning, &tick_format, right - left));
        }
        if light {
            caption.extend(wrap(symmetry::LIGHT_NOTE, &tick_format, right - left));
        }
    } else if let Some(note) = plot.symmetry_note(range) {
        caption.extend(wrap(&note, &tick_format, right - left));
        if let Some((_, meaning)) = &key {
            caption.extend(wrap(meaning, &tick_format, right - left));
        }
    } else if scan {
        let verdict = plot.verdict_text(light);
        let (head, rest) = verdict.split_once(" · ").unwrap_or((&verdict, ""));
        caption.push(head.to_owned());
        caption.extend(wrap(rest, &tick_format, right - left));
        if let Some((_, meaning)) = &key {
            caption.extend(wrap(meaning, &tick_format, right - left));
        }
        // A teaching figure keeps the caveat of the promoted configuration.
        if light {
            caption.extend(wrap(symmetry::LIGHT_NOTE, &tick_format, right - left));
        }
    }
    let extra = caption.len() + usize::from(key.is_some());
    let height = pt(HEIGHT_PT) + legend_row * extra as f32;
    let bottom = height - pad - legend_row * (legend.len() + extra) as f32 - tick_height - pt(3.);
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

    if correlation.is_none() {
        if let Some(edges) = plot.gap_band() {
            let edges: Vec<_> = edges
                .into_iter()
                .map(|(coordinate, homo, lumo)| (x(coordinate), homo, lumo))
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
        if colored {
            // Each track along its character, one pen per label and occupancy.
            type Runs = Vec<Vec<(f32, f64)>>;
            let mut groups: Vec<(symmetry::LineStyle, Runs)> = vec![];
            let class =
                |id: usize, k: usize| symmetry::electrons_class(plot.electrons(light, id, k));
            let mut add = |key: symmetry::LineStyle, a: (f32, f64), b: (f32, f64)| {
                if !groups.iter().any(|(g, _)| *g == key) {
                    groups.push((key.clone(), vec![]));
                }
                if let Some((_, runs)) = groups.iter_mut().find(|(g, _)| *g == key) {
                    match runs.last_mut() {
                        Some(run) if run.last() == Some(&a) => run.push(b),
                        _ => runs.push(vec![a, b]),
                    }
                }
            };
            for (id, track) in plot.tracks() {
                let at = |k: usize| (x(plot.coordinate(k)), plot.track_energy(track, k));
                for k in 1..samples {
                    // A line that does not carry over breaks with a short cap each side.
                    if !plot.joined(id, k) {
                        for (sample, dx) in [(k - 1, pt(1.5)), (k, -pt(1.5))] {
                            let (cx, e) = at(sample);
                            add(
                                (plot.label(id, sample), class(id, sample)),
                                (cx, e),
                                (cx + dx, e),
                            );
                        }
                        continue;
                    }
                    add(
                        (plot.segment_label(id, k), class(id, k - 1)),
                        at(k - 1),
                        at(k),
                    );
                }
            }
            for ((label, class), runs) in groups {
                let commands = polylines(&mut runs.into_iter());
                if commands.is_empty() {
                    continue;
                }
                let color = match label.as_deref().map(symmetry::hue) {
                    Some(Some(hue)) => Color::Palette(hue, Row::Strong),
                    None if class > 0 => Color::Ink,
                    _ => Color::Custom([150, 150, 150]),
                };
                let (width, pattern) = match class {
                    2 => (line_width, LinePattern::Solid),
                    1 => (line_width * 0.6, LinePattern::Solid),
                    _ => (line_width * 0.7, LinePattern::Dashed),
                };
                // Where symmetry is lost the line fades, as in the panel: thin and grey.
                let width = if label.as_deref().is_some_and(|l| l.contains('?')) {
                    line_width * 0.5
                } else {
                    width
                };
                graphics.push(pen(id(), commands, style(color, width, pattern)));
            }
        }
        // Energy order, split where a level changes occupancy.
        for (occupied, color, width) in [
            (false, Color::Custom([150, 150, 150]), line_width * 0.7),
            (true, Color::Ink, line_width),
        ]
        .into_iter()
        .filter(|_| !colored)
        {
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
        let mut character = plot.tracks().filter(|_| !colored).flat_map(|(id, track)| {
            (1..samples)
                .filter(|&k| plot.level(track, k - 1) != plot.level(track, k) && plot.joined(id, k))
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
        // A scan's highlight keeps the track's occupation style: solid, thin or dashed.
        for &(_, track, hue) in legend.iter().rev() {
            let line = track_line(track);
            let mut runs: Vec<(u8, Vec<(f32, f64)>)> = vec![];
            for (k, pair) in line.windows(2).enumerate() {
                let &[a, b] = pair else { continue };
                if !plot.joined(track, k + 1) {
                    runs.push((u8::MAX, vec![]));
                    continue;
                }
                let class = if colored {
                    symmetry::electrons_class(plot.electrons(light, track, k))
                } else {
                    2
                };
                match runs.last_mut() {
                    Some((c, run)) if *c == class => run.push(b),
                    _ => runs.push((class, vec![a, b])),
                }
            }
            for (class, run) in runs {
                let commands = polylines(&mut std::iter::once(run));
                let (width, pattern) = match class {
                    2 => (line_width * 2., LinePattern::Solid),
                    1 => (line_width * 1.2, LinePattern::Solid),
                    _ => (line_width * 1.4, LinePattern::Dashed),
                };
                if !commands.is_empty() {
                    graphics.push(pen(
                        id(),
                        commands,
                        style(Color::Palette(hue, Row::Strong), width, pattern),
                    ));
                }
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
                commands.extend(ring(x(c), y(e), r));
            }
            if !commands.is_empty() {
                graphics.push(pen(
                    id(),
                    commands,
                    style(Color::Palette(Hue::Amber, Row::Strong), width, pattern),
                ));
            }
        }
        // Symmetry crossings: dashed where a break hides exactly where the lines cross.
        let crossings = plot.symmetry_crossings();
        for resolved in [true, false] {
            let rings: Vec<_> = crossings
                .iter()
                .filter(|r| r.resolved == resolved && (range.0..=range.1).contains(&r.energy))
                .flat_map(|r| ring(x(r.x), y(r.energy), pt(4.5)))
                .collect();
            if !rings.is_empty() {
                graphics.push(pen(
                    id(),
                    rings,
                    style(
                        Color::Palette(Hue::Amber, Row::Strong),
                        line_width * 1.3,
                        if resolved {
                            LinePattern::Solid
                        } else {
                            LinePattern::Dashed
                        },
                    ),
                ));
            }
        }
    }
    let mut annotations = vec![];
    if let Some(c) = &correlation {
        let at = |fraction: f32| left + (right - left) * fraction;
        for level in &c.levels {
            let color_of = |label: &Option<String>| match label.as_deref().map(symmetry::hue) {
                Some(Some(hue)) => Color::Palette(hue, Row::Strong),
                _ if level.electrons > 0 => Color::Ink,
                _ => Color::Custom([150, 150, 150]),
            };
            let color = color_of(&level.label);
            let (y0, y1) = (level.reactant, level.product);
            // Each end's bar in its own label's color.
            for (bar, label) in [
                (
                    vec![(at(wh::LEFT_BARS.0), y0), (at(wh::LEFT_BARS.1), y0)],
                    &level.label,
                ),
                (
                    vec![(at(wh::RIGHT_BARS.0), y1), (at(wh::RIGHT_BARS.1), y1)],
                    &level.product_label,
                ),
            ] {
                let bar = polylines(&mut std::iter::once(bar));
                if !bar.is_empty() {
                    graphics.push(pen(
                        id(),
                        bar,
                        style(color_of(label), line_width * 2., LinePattern::Solid),
                    ));
                }
            }
            let link = polylines(&mut std::iter::once(vec![
                (at(wh::LEFT_BARS.1), y0),
                (at(wh::RIGHT_BARS.0), y1),
            ]));
            let (width, pattern) = match level.electrons {
                2 => (line_width, LinePattern::Solid),
                1 => (line_width * 0.6, LinePattern::Solid),
                _ => (line_width * 0.7, LinePattern::Dashed),
            };
            if !link.is_empty() {
                graphics.push(pen(id(), link, style(color, width, pattern)));
            }
        }
        for (product, x0, toward) in [
            (false, at(wh::LEFT_BARS.0), 1.),
            (true, at(wh::RIGHT_BARS.1), -1.),
        ] {
            let column = (right - left) * 0.45;
            let fits = |text: &str| layout(text, &tick_format).width <= column;
            for (e, content) in wh::tags(&c.levels, product, y, tick_height, fits) {
                if !(range.0..=range.1).contains(&e) {
                    continue;
                }
                let w = layout(&content, &tick_format).width;
                annotations.push(annotation(
                    id(),
                    content,
                    tick_format.clone(),
                    p(x0 + toward * w / 2., y(e) - tick_height * 0.6),
                    0.,
                ));
            }
        }
        if let Some((t, energy)) = plot.correlation_ring(c)
            && (range.0..=range.1).contains(&energy)
        {
            let cx = at(wh::LEFT_BARS.1) + (at(wh::RIGHT_BARS.0) - at(wh::LEFT_BARS.1)) * t as f32;
            graphics.push(pen(
                id(),
                ring(cx, y(energy), pt(4.5)).to_vec(),
                style(
                    Color::Palette(Hue::Amber, Row::Strong),
                    line_width * 1.3,
                    LinePattern::Solid,
                ),
            ));
        }
    }
    let amber = |width| {
        style(
            Color::Palette(Hue::Amber, Row::Strong),
            width,
            LinePattern::Solid,
        )
    };
    match plot.mark(&plot.verdict(light), light).filter(|_| scan) {
        Some(Mark::Crossing { distance, energy }) if (range.0..=range.1).contains(&energy) => {
            graphics.push(pen(
                id(),
                ring(x(distance), y(energy), pt(4.5)).to_vec(),
                amber(line_width * 1.3),
            ));
        }
        Some(Mark::Gap { sample, ev }) => {
            if let Some(homo) = plot.diagram.scan_homo() {
                let cx = x(plot.coordinate(sample));
                let [y0, y1] =
                    [homo, homo + 1].map(|r| y(plot.energy(sample, r).clamp(range.0, range.1)));
                let cap = pt(2.5);
                graphics.push(pen(
                    id(),
                    vec![
                        PathCommand::Move(p(cx - cap, y0)),
                        PathCommand::Line(p(cx + cap, y0)),
                        PathCommand::Move(p(cx, y0)),
                        PathCommand::Line(p(cx, y1)),
                        PathCommand::Move(p(cx - cap, y1)),
                        PathCommand::Line(p(cx + cap, y1)),
                    ],
                    amber(line_width * 1.3),
                ));
                let text = format!("{ev:.2}\u{a0}eV");
                let w = layout(&text, &tick_format).width;
                let tx = if cx > (left + right) / 2. {
                    cx - pt(3.) - w / 2.
                } else {
                    cx + pt(3.) + w / 2.
                };
                annotations.push(annotation(
                    id(),
                    text,
                    tick_format.clone(),
                    p(tx, (y0 + y1) / 2.),
                    0.,
                ));
            }
        }
        _ => {}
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
    let (ends, positions) = if let Some(c) = &correlation {
        let middle = |(a, b): (f32, f32)| left + (right - left) * (a + b) / 2.;
        // An undecided diagram has no bars, so no columns to name.
        let [start, end] = if c.levels.is_empty() {
            Default::default()
        } else {
            c.columns(plot)
        };
        (
            [start, String::new(), end],
            [
                middle(wh::LEFT_BARS),
                (left + right) / 2.,
                middle(wh::RIGHT_BARS),
            ],
        )
    } else {
        (
            plot.fitted_axis_labels((left, x(plot.coordinate(plot.ts)), right), |text| {
                layout(text, &tick_format).width
            }),
            [left, x(plot.coordinate(plot.ts)), right],
        )
    };
    let row_y = bottom + pt(2.) + tick_height / 2.;
    for (text, cx) in ends
        .iter()
        .map(String::as_str)
        .zip(positions)
        .filter(|(text, _)| !text.is_empty())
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
    let mut row = legend.len();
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
        let text = format!("{name} · {}", plot.occupancy_word(track, light));
        let w = layout(&text, &tick_format).width;
        annotations.push(annotation(
            id(),
            text,
            tick_format.clone(),
            p(left + pt(13.) + w / 2., cy),
            0.,
        ));
    }
    if let Some((labels, _)) = &key {
        let cy = row_y + tick_height + legend_row * row as f32;
        let mut cx = left;
        for label in labels {
            let hue = symmetry::hue(label).unwrap_or(Hue::Blue);
            graphics.push(pen(
                id(),
                vec![
                    PathCommand::Move(p(cx, cy)),
                    PathCommand::Line(p(cx + pt(8.), cy)),
                ],
                style(
                    Color::Palette(hue, Row::Strong),
                    line_width * 2.,
                    LinePattern::Solid,
                ),
            ));
            let w = layout(label, &tick_format).width;
            annotations.push(annotation(
                id(),
                (*label).into(),
                tick_format.clone(),
                p(cx + pt(10.) + w / 2., cy),
                0.,
            ));
            cx += pt(16.) + w;
        }
        row += 1;
    }
    for line in caption {
        let cy = row_y + tick_height + legend_row * row as f32;
        let w = layout(&line, &tick_format).width;
        annotations.push(annotation(
            id(),
            line,
            tick_format.clone(),
            p(left + w / 2., cy),
            0.,
        ));
        row += 1;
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
