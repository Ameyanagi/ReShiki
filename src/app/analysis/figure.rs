// SPDX-License-Identifier: MIT OR Apache-2.0
//! Analysis figures use the same editable shapes and text for preview and placement.
//! The editor groups them on insertion, after assigning destination object IDs.

use super::{Data, current};
use reshiki::{
    canvas_theme::{CanvasTheme, ColorTheme},
    document::{Document, Point},
    editing::{ELEMENTS, covalent_radius},
    geometry::{Point3, Rotation, ViewFrame},
    graphics::{Effects, Graphic, GraphicKind, GraphicStyle, PathCommand, PathCommand::*},
    models3d::surface::{
        mesh::Mesh,
        volume::topology::{CriticalKind, CriticalPoint},
    },
    palette::Color,
    path_orbitals::{figure::annotation, scale::nice_scale},
    qcdata::Frame,
    typography::{TextFormat, TextStyle},
};
use std::collections::BTreeMap;

mod overlays;
#[cfg(test)]
mod tests;

const SIGNED: &str = "sign(λ₂)ρ (e/bohr³)";
const LIMIT: f32 = 0.05;
const CENTER: f32 = 260.;

pub(super) fn contact_color(signed: f32) -> [u8; 3] {
    let end = if signed < 0. {
        [32., 83., 205.]
    } else {
        [222., 56., 45.]
    };
    let t = (signed.abs() / LIMIT).min(1.);
    let mut rgb = [30_u8, 171, 93];
    for (channel, target) in rgb.iter_mut().zip(end) {
        *channel = (f32::from(*channel) * (1. - t) + target * t).round() as u8;
    }
    rgb
}

fn line(stroke: Color, width_pt: f32) -> GraphicStyle {
    GraphicStyle {
        stroke,
        width_pt,
        ..Default::default()
    }
}

fn pen(commands: Vec<PathCommand>, style: GraphicStyle) -> Graphic {
    let mut g = Graphic::pen_curve(0, Point::default(), Point::new(1., 0.), style);
    g.path = commands;
    g.node_types.clear();
    g
}

fn circle(p: Point, radius: f32, style: GraphicStyle) -> Graphic {
    Graphic::dragged(
        0,
        GraphicKind::Ellipse,
        p.offset(-radius, -radius),
        p.offset(radius, radius),
        style,
        Default::default(),
        false,
    )
}

#[derive(Default)]
struct Figure(Document);

impl Figure {
    fn next_id(&self) -> u64 {
        (self.0.graphics.len() + self.0.annotations.len() + 1) as u64
    }

    fn add(&mut self, mut g: Graphic) {
        g.id = self.next_id();
        self.0.graphics.push(g);
    }

    fn label(&mut self, p: Point, text: impl Into<String>, size_pt: f32, angle: f32) {
        let id = self.next_id();
        let format = TextFormat {
            style: TextStyle {
                size_pt,
                ..Default::default()
            },
            ..Default::default()
        };
        self.0
            .annotations
            .push(annotation(id, text.into(), format, p, angle));
    }
}

pub(super) fn plot(data: &Data) -> Result<Document, String> {
    let Data::Contacts {
        scatter,
        igm,
        source,
        ..
    } = data
    else {
        return Err("A scatter plot requires NCI or IGM samples.".into());
    };
    let max = scatter
        .iter()
        .map(|&[_, y]| y)
        .reduce(f32::max)
        .ok_or("No samples in the signed density window.")?;
    let (_, top, ticks) = nice_scale(0., f64::from(max.max(1e-6)));
    let precision = (4. / top).log10().ceil().max(0.) as usize;
    let mut fig = Figure::default();
    let p = Point::new;
    let (left, right, bottom) = (92., 489., 284.);
    let mid = (left + right) * 0.5;
    let x = |v: f32| mid + v / LIMIT * (right - left) * 0.5;
    let y = |v: f64| bottom - (v / top) as f32 * 270.;
    let mut axes = vec![
        Move(p(left, y(top))),
        Line(p(left, bottom)),
        Line(p(right, bottom)),
    ];
    let mut guides = vec![Move(p(mid, y(top))), Line(p(mid, bottom))];
    for t in ticks {
        if t > 0. {
            guides.extend([Move(p(left, y(t))), Line(p(right, y(t)))]);
        }
        axes.extend([Move(p(left - 5., y(t))), Line(p(left, y(t)))]);
        fig.label(p(58., y(t)), format!("{t:.precision$}"), 5.4, 0.);
    }
    for (i, label) in [
        (-2, "−0.05"),
        (-1, "−0.025"),
        (0, "0"),
        (1, "0.025"),
        (2, "0.05"),
    ] {
        let at = x(i as f32 * LIMIT * 0.5);
        axes.extend([Move(p(at, bottom)), Line(p(at, bottom + 5.))]);
        fig.label(p(at, bottom + 19.), label, 5.4, 0.);
    }
    fig.label(p(mid, bottom + 47.), SIGNED, 6.4, 0.);
    fig.label(p(mid, bottom + 73.), source, 5.6, 0.);
    let title = if *igm {
        "Interfragment δg (e/bohr⁴)"
    } else {
        "Reduced density gradient"
    };
    fig.label(p(11., y(top * 0.5)), title, 6.4, -90.);
    fig.add(pen(guides, line(Color::Custom([211, 219, 225]), 0.25)));
    fig.add(pen(axes, line(Color::Ink, 0.48)));
    // Round-capped marks keep dense samples compact, one editable path per colour.
    let mut marks = BTreeMap::<_, Vec<_>>::new();
    for &[density, value] in scatter {
        let at = p(x(density), y(f64::from(value)));
        let band = (density / LIMIT * 32.).round() as i32;
        marks
            .entry(band)
            .or_default()
            .extend([Move(at.offset(-0.08, 0.)), Line(at.offset(0.08, 0.))]);
    }
    for (band, commands) in marks {
        let rgb = contact_color(band as f32 * LIMIT / 32.);
        fig.add(pen(commands, line(Color::Custom(rgb), 1.05)));
    }
    Ok(fig.0)
}

fn xyz([x, y, z]: [f64; 3]) -> Point3 {
    Point3 { x, y, z }
}

pub(super) fn diagram(
    frame: &Frame,
    rotation: [f32; 4],
    data: &Data,
    selected: Option<usize>,
) -> Result<Document, String> {
    let mut view = ViewFrame {
        rotation: Rotation::from_quaternion(rotation.map(f64::from)),
        // Keep depth slices relative to the molecule when an input is translated.
        model_center: xyz(*frame
            .positions_angstrom
            .first()
            .ok_or("The model has no atoms.")?),
        drawing_center: Point::default(),
        depth_center: 0.,
        units_per_angstrom: 1.,
    };
    let mesh = match data {
        Data::Contacts { mesh, .. } => Some(mesh.as_ref()),
        Data::Current { mesh, .. } => mesh.as_deref(),
        Data::Topology { .. } => None,
    };
    let mut lo = Point::new(f32::INFINITY, f32::INFINITY);
    let mut hi = Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut include = |pos| {
        let (p, _) = view.project(xyz(pos));
        lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
    };
    for &pos in &frame.positions_angstrom {
        include(pos);
    }
    if let Some(mesh) = mesh {
        for point in &mesh.positions {
            include(point.map(f64::from));
        }
    }
    match data {
        Data::Topology { points, .. } => {
            for cp in points {
                include(cp.position);
                cp.path.iter().copied().for_each(&mut include);
            }
        }
        Data::Current { data, .. } => {
            for arrow in &data.arrows {
                include(arrow.position);
            }
        }
        _ => {}
    }
    let scale = (440. / (hi.x - lo.x)).min(300. / (hi.y - lo.y)).min(125.);
    view.units_per_angstrom = f64::from(scale);
    view.drawing_center = Point::new(CENTER - (lo.x + hi.x) * scale / 2., 40. - lo.y * scale);
    let key = 110. + (hi.y - lo.y) * scale;
    let atoms: Vec<_> = frame
        .positions_angstrom
        .iter()
        .zip(&frame.numbers)
        .map(|(&pos, &z)| {
            let symbol = ELEMENTS.get(usize::from(z) - 1).copied().unwrap_or("");
            let (point, depth) = view.project(xyz(pos));
            let radius = ((0.115 + 0.20 * covalent_radius(symbol) as f32) * scale).clamp(3., 32.);
            let rgb = if z == 1 {
                [228, 233, 239]
            } else {
                ColorTheme::Presentation
                    .element_swatch(symbol, CanvasTheme::Light)
                    .unwrap_or([133, 144, 154])
            };
            (point, depth, radius, rgb)
        })
        .collect();

    let mut layers = vec![];
    // Display distance connectivity as a neutral skeleton, distinct from bond paths.
    for [a, b] in
        reshiki::reaction_profile::bonds(frame).ok_or("Cannot draw this molecular geometry.")?
    {
        let (Some(&(p, z1, r1, _)), Some(&(q, z2, r2, _))) = (atoms.get(a), atoms.get(b)) else {
            continue;
        };
        let distance = p.distance(q);
        if distance <= r1 + r2 {
            continue;
        }
        let ends = vec![
            Move(p.lerp(q, r1 / distance)),
            Line(q.lerp(p, r2 / distance)),
        ];
        let width = (scale * 0.046).clamp(0.8, 4.5);
        for (rgb, w) in [([99, 110, 123], width), ([183, 192, 201], width * 0.68)] {
            layers.push((
                (z1 + z2) * 0.5,
                pen(ends.clone(), line(Color::Custom(rgb), w)),
            ));
        }
    }
    for &(p, depth, radius, rgb) in &atoms {
        let style = GraphicStyle {
            fill: Some(Color::Custom(rgb)),
            effects: Effects {
                shaded: true,
                ..Default::default()
            },
            ..line(Color::Custom([66, 77, 91]), 0.38)
        };
        layers.push((depth, circle(p, radius, style)));
    }
    if let Some(mesh) = mesh {
        overlays::surface(&view, mesh, &mut layers);
    }
    layers.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    let mut fig = Figure::default();
    for (_, graphic) in layers {
        fig.add(graphic);
    }
    match data {
        Data::Contacts { igm, source, .. } => {
            let contour = if *igm {
                "IGM δg = 0.005 a.u."
            } else {
                "RDG = 0.5"
            };
            fig.label(
                Point::new(CENTER, key + 74.),
                format!("{contour} · {source}"),
                5.6,
                0.,
            );
            for i in -32..=32 {
                let at = CENTER + i as f32 * 6.;
                let color = Color::Custom(contact_color(i as f32 * LIMIT / 32.));
                fig.add(pen(
                    vec![
                        Move(Point::new(at, key - 7.)),
                        Line(Point::new(at, key + 7.)),
                    ],
                    GraphicStyle {
                        flat_caps: true,
                        ..line(color, 2.2)
                    },
                ));
            }
            for (x, label) in [(-192., "−0.05"), (0., "0"), (192., "+0.05")] {
                fig.label(Point::new(CENTER + x, key + 22.), label, 5.5, 0.);
            }
            fig.label(Point::new(CENTER, key + 47.), SIGNED, 6.4, 0.);
        }
        Data::Topology { points, source } => {
            fig.label(Point::new(CENTER, key + 30.), source, 5.6, 0.);
            let obstacles = atoms.into_iter().map(|(p, _, r, _)| (p, r)).collect();
            overlays::topology(&mut fig, &view, points, selected, obstacles, key);
        }
        Data::Current { data, iso, .. } => overlays::current(&mut fig, &view, data, *iso, key),
    }
    Ok(fig.0)
}
