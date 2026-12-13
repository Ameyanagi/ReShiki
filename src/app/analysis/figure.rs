// SPDX-License-Identifier: MIT OR Apache-2.0
//! Analysis figures use the same editable shapes and text for preview and placement.
//! The editor groups them on insertion, after assigning destination object IDs.

use super::{Data, current};
use crate::app::xtb::uv_vis::{figure::boxed_axes, plot::Axis};
use reshiki::{
    document::{Document, Point},
    editing::{ELEMENTS, covalent_radius},
    geometry::{Point3, Rotation, ViewFrame},
    graphics::{
        Columns, Effects, Graphic, GraphicKind, GraphicStyle, Journal, PathCommand, PathCommand::*,
    },
    models3d::surface::{
        mesh::Mesh,
        volume::topology::{CriticalKind, CriticalPoint},
    },
    palette::{Color, Hue, Palette, Row},
    path_orbitals::figure::annotation,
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

// Interpolate the same three theme swatches for the scatter, colour bar and isosurface.
fn contact_color(palette: &Palette, signed: f32) -> [u8; 3] {
    let end = palette.swatch(if signed < 0. { Hue::Blue } else { Hue::Red }, Row::Strong);
    let t = (signed.abs() / LIMIT).min(1.);
    let mut rgb = palette.swatch(Hue::Green, Row::Strong);
    for (channel, target) in rgb.iter_mut().zip(end) {
        *channel = (f32::from(*channel) * (1. - t) + f32::from(target) * t).round() as u8;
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

struct Figure(Document);

impl Figure {
    fn new(drawing: &Document) -> Self {
        Self(Document {
            drawing_style: drawing.drawing_style.clone(),
            canvas_theme: drawing.canvas_theme,
            color_theme: drawing.color_theme,
            custom_theme: drawing.custom_theme.clone(),
            ..Default::default()
        })
    }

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
                family: Journal::for_style(&self.0.drawing_style).metrics().0.into(),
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

pub(super) fn plot(data: &Data, drawing: &Document) -> Result<Document, String> {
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
    let mut fig = Figure::new(drawing);
    let palette = Palette::of(drawing);
    let axis = Axis::up_to(f64::from(max));
    let title = if *igm {
        "Interfragment δg (e/bohr⁴)"
    } else {
        "Reduced density gradient"
    };
    let ticks = ["−0.05", "−0.025", "0", "0.025", "0.05"]
        .into_iter()
        .enumerate()
        .map(|(i, text)| (i as f64 / 4., text.into()));
    let mut id = 0;
    let mut axes = boxed_axes(
        &fig.0,
        &axis,
        &[(title, false)],
        None,
        SIGNED,
        ticks,
        &mut || {
            id += 1;
            id
        },
    );
    fig.0.graphics = std::mem::take(&mut axes.graphics);
    fig.0.annotations = std::mem::take(&mut axes.annotations);
    let (_, _, tick_size, _) = Journal::for_style(&drawing.drawing_style).metrics();
    let (width, height) = Columns::One.size_pt();
    let pt = |v| drawing.drawing_style.world(v);
    fig.label(
        Point::new(pt(width / 2.), pt(height + tick_size / 2.)),
        source,
        tick_size,
        0.,
    );
    // Round-capped marks keep dense samples compact, one editable path per colour.
    let mut marks = BTreeMap::<_, Vec<_>>::new();
    for &[density, value] in scatter {
        let at = axes.point(
            f64::from(density / LIMIT + 1.) / 2.,
            f64::from(value) / axis.max,
        );
        let band = (density / LIMIT * 32.).round() as i32;
        marks
            .entry(band)
            .or_default()
            .extend([Move(at.offset(-0.08, 0.)), Line(at.offset(0.08, 0.))]);
    }
    for (band, commands) in marks {
        let rgb = contact_color(&palette, band as f32 * LIMIT / 32.);
        fig.add(pen(
            commands,
            line(Color::Custom(rgb), 2. * axes.line_width),
        ));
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
    drawing: &Document,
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
            let rgb = reshiki::models3d::element_color(drawing, symbol);
            (point, depth, radius, rgb)
        })
        .collect();

    let palette = Palette::of(drawing);
    let (_, label_size, tick_size, line_width) =
        Journal::for_style(&drawing.drawing_style).metrics();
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
        let mut stick = line(Color::Ink, width);
        stick.effects.opacity = Some(0.35);
        layers.push(((z1 + z2) * 0.5, pen(ends, stick)));
    }
    for &(p, depth, radius, rgb) in &atoms {
        let style = GraphicStyle {
            fill: Some(Color::Custom(rgb)),
            effects: Effects {
                shaded: true,
                ..Default::default()
            },
            ..line(Color::Ink, line_width / 2.)
        };
        layers.push((depth, circle(p, radius, style)));
    }
    if let Some(mesh) = mesh {
        overlays::surface(&view, mesh, &palette, &mut layers);
    }
    layers.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    let mut fig = Figure::new(drawing);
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
                Point::new(CENTER, key + 92.),
                format!("{contour} · {source}"),
                tick_size,
                0.,
            );
            for i in -32..=32 {
                let at = CENTER + i as f32 * 6.;
                let color = Color::Custom(contact_color(&palette, i as f32 * LIMIT / 32.));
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
                fig.label(Point::new(CENTER + x, key + 24.), label, tick_size, 0.);
            }
            fig.label(Point::new(CENTER, key + 57.), SIGNED, label_size, 0.);
        }
        Data::Topology { points, source } => {
            fig.label(Point::new(CENTER, key + 34.), source, tick_size, 0.);
            let obstacles = atoms.into_iter().map(|(p, _, r, _)| (p, r)).collect();
            overlays::topology(&mut fig, &view, points, selected, obstacles, key);
        }
        Data::Current { data, iso, .. } => overlays::current(&mut fig, &view, data, *iso, key),
    }
    Ok(fig.0)
}
