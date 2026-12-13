// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use reshiki::{arrows::Head, graphics::PathHeads};

pub(super) fn topology(
    fig: &mut Figure,
    project: &impl Fn([f64; 3]) -> Point,
    points: &[CriticalPoint],
    selected: Option<usize>,
    mut occupied: Vec<(Point, f32)>,
    key: f32,
) {
    use CriticalKind::*;
    let (_, _, tick_size, line_width) = Journal::for_style(&fig.0.drawing_style).metrics();
    let color = |kind| {
        Color::Palette(
            match kind {
                Bond => Hue::Teal,
                Ring => Hue::Red,
                Cage => Hue::Purple,
            },
            Row::Strong,
        )
    };
    let mut sites = vec![];
    let mut paths = vec![];
    for (index, cp) in points.iter().enumerate() {
        let highlighted = selected == Some(index);
        if cp.path.len() > 1 {
            let path = cp
                .path
                .iter()
                .enumerate()
                .map(|(i, &pos)| {
                    let p = project(pos);
                    paths.push(p);
                    if i == 0 { Move(p) } else { Line(p) }
                })
                .collect();
            let mut stroke = line(
                color(cp.kind),
                if highlighted {
                    2. * line_width
                } else {
                    line_width
                },
            );
            stroke.pattern = reshiki::graphics::LinePattern::Dashed;
            fig.add(pen(path, stroke));
        }
        let p = project(cp.position);
        occupied.push((p, 8.));
        sites.push((highlighted, index, p, color(cp.kind)));
    }
    // Give the selected point the first available label and paint it last.
    sites.sort_by_key(|&(selected, ..)| selected);
    for &(highlighted, index, p, _) in sites.iter().rev() {
        let label = (index + 1).to_string();
        let radius = fig.0.drawing_style.world(tick_size) * (0.4 + label.len() as f32 * 0.24);
        let mut placed = None;
        'candidate: for gap in [10., 18., 26.] {
            for angle in [0., 90., 180., 270., 45., 135., 225., 315.] {
                let at = p.offset(0., -radius - gap).turned(p, angle);
                if occupied.iter().all(|(q, r)| q.distance(at) > radius + r)
                    && paths.iter().all(|q| q.distance(at) > radius + 1.)
                {
                    placed = Some(at);
                    break 'candidate;
                }
            }
        }
        // Crowded projections retain every marker. Selecting one always
        // reveals its number, even when there is no free space around it.
        if let Some(at) = placed.or_else(|| highlighted.then(|| p.offset(0., -23.))) {
            fig.label(at, label, tick_size, 0.);
            occupied.push((at, radius));
        }
    }
    for (highlighted, _, p, fill) in sites {
        if highlighted {
            fig.add(circle(p, 11., line(Color::Ink, 0.7)));
        }
        fig.add(circle(
            p,
            if highlighted { 8. } else { 6. },
            GraphicStyle {
                fill: Some(fill),
                ..line(Color::Paper, 0.55)
            },
        ));
    }
    let kinds: Vec<_> = [(Bond, "Bond CP"), (Ring, "Ring CP"), (Cage, "Cage CP")]
        .into_iter()
        .filter(|(kind, _)| points.iter().any(|p| p.kind == *kind))
        .collect();
    for (i, &(kind, name)) in kinds.iter().enumerate() {
        let x = CENTER + 10. + (i as f32 - (kinds.len() - 1) as f32 / 2.) * 156.;
        let ink = color(kind);
        fig.add(circle(
            Point::new(x - 62., key),
            6.,
            GraphicStyle {
                fill: Some(ink),
                ..line(ink, 0.25)
            },
        ));
        fig.label(Point::new(x, key), name, tick_size, 0.);
    }
}

pub(super) fn current(
    fig: &mut Figure,
    project: &impl Fn([f64; 3]) -> Point,
    rotation: Rotation,
    data: &current::Data,
    iso: f32,
    key: f32,
) {
    use current::Axis;
    // Keep a real local maximum where different depths project to the
    // same small area. Draw directions only, never mix opposing vectors.
    let mut peaks = BTreeMap::new();
    for arrow in &data.arrows {
        let p = project(arrow.position);
        let bin = ((p.x / 18.).floor() as i32, (p.y / 18.).floor() as i32);
        let [x, y, z] = arrow.vector;
        let magnitude = x.hypot(y).hypot(z);
        let best = peaks.entry(bin).or_insert((0., p, arrow));
        if magnitude > best.0 {
            *best = (magnitude, p, arrow);
        }
    }
    let direction = |fig: &mut Figure, p: Point, vector, size: f32, color| {
        let Point3 { x, y, z } = rotation.apply(xyz(vector));
        let length = x.hypot(y);
        let style = line(color, size * 0.031);
        if length < 0.08 * z.abs() {
            // A dot exits the page, a cross enters the page.
            fig.add(circle(p, size * 0.34, style.clone()));
            if z > 0. {
                fig.add(circle(
                    p,
                    size * 0.08,
                    GraphicStyle {
                        fill: Some(color),
                        ..style
                    },
                ));
            } else {
                let t = size * 0.19;
                fig.add(pen(
                    vec![
                        Move(p.offset(-t, -t)),
                        Line(p.offset(t, t)),
                        Move(p.offset(-t, t)),
                        Line(p.offset(t, -t)),
                    ],
                    style,
                ));
            }
        } else {
            let dx = (x / length) as f32 * size * 0.5;
            let dy = -(y / length) as f32 * size * 0.5;
            let mut g = pen(
                vec![Move(p.offset(-dx, -dy)), Line(p.offset(dx, dy))],
                style,
            );
            g.heads = Some(PathHeads {
                head: Head::Full,
                head_length_pt: size * 0.128,
                head_width_pt: size * 0.061,
                ..Default::default()
            });
            fig.add(g);
        }
    };
    // A single centroid cannot classify circulation around multiple rings.
    for (_, p, arrow) in peaks.into_values() {
        direction(
            fig,
            p,
            arrow.vector,
            16.,
            Color::Palette(Hue::Blue, Row::Strong),
        );
    }
    let (_, _, tick_size, _) = Journal::for_style(&fig.0.drawing_style).metrics();
    let axis = match data.axis {
        Axis::X => [1., 0., 0.],
        Axis::Y => [0., 1., 0.],
        Axis::Z => [0., 0., 1.],
    };
    direction(fig, Point::new(64., key), axis, 28., Color::Ink);
    fig.label(
        Point::new(128., key),
        format!("B₀ (+{})", data.axis),
        tick_size,
        0.,
    );
    let level = if data.scalar.is_some() {
        format!("ACID {iso}")
    } else {
        "Current direction".into()
    };
    fig.label(Point::new(334., key), level, tick_size, 0.);
}
