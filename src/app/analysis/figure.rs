// SPDX-License-Identifier: MIT OR Apache-2.0
//! Analysis figures use the same editable shapes and text for preview and placement.
//! The editor groups them on insertion, after assigning destination object IDs.

use super::{Data, current};
use crate::app::xtb::uv_vis::{figure::boxed_axes, plot::Axis};
use reshiki::{
    document::{Document, Point},
    editing,
    geometry::{Point3, Rotation},
    graphics::{Columns, Graphic, GraphicKind, GraphicStyle, Journal, PathCommand, PathCommand::*},
    models3d::surface::{
        volume::nci::ContactRamp,
        volume::topology::{CriticalKind, CriticalPoint},
    },
    models3d::{self, Display, Style},
    palette::{Color, Hue, Palette, Row},
    path_orbitals::figure::annotation,
    purpose::{self, Purpose},
    typography::{TextFormat, TextStyle},
};
use std::collections::BTreeMap;

mod overlays;
#[cfg(test)]
mod tests;

const SIGNED: &str = "sign(λ₂)ρ (e/bohr³)";
pub(super) const LIMIT: f32 = 0.05;
const CENTER: f32 = 260.;

// Interpolate the same three theme swatches for the scatter, colour bar and isosurface.
fn contact_color(palette: &Palette, signed: f32) -> [u8; 3] {
    ContactRamp::new(palette).color((signed / LIMIT + 1.) * 0.5)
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
        self.0.next_id()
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
    index: usize,
    rotation: [f32; 4],
    data: &Data,
    selected: Option<usize>,
    drawing: &Document,
) -> Result<Document, String> {
    let source = drawing
        .models
        .get(index)
        .ok_or("Select a current 3D model.")?;
    let ids = source.linked_ids(drawing);
    let mut doc = editing::selection(drawing, &ids);
    doc.science = Default::default();
    doc.groups.clear();
    purpose::set(&mut doc, &ids, Purpose::Illustration);
    // Copy just this conformer and its chemistry, never other panels,
    // displacement overlays or the calculation's original orbital.
    let mut model = source.clone();
    model.display = Display::ThreeD;
    model.rotation = rotation;
    model.surface = None;
    model.panels.clear();
    model.overlay.clear();
    model.morph = None;
    model.turning = false;
    model.volume = match data {
        Data::Contacts { surface, .. } => Some(surface.placed()),
        Data::Current { surface, .. } => surface.as_ref().map(|s| s.placed()),
        Data::Topology { .. } => None,
    };
    if model.volume.is_some() && matches!(model.style, Style::Wireframe | Style::Ellipsoids) {
        model.style = Style::BallStick;
    }
    model.size = 440.;
    model.offset = Point::default();
    let origin = models3d::frame_origin(&doc, &model).ok_or("Missing analysis model.")?;
    model.offset = Point::new(CENTER - origin.x, CENTER - origin.y);
    model.manual_frame = true;
    let key = CENTER + model.size / 2. + 36.;
    let palette = Palette::of(drawing);
    let (_, label_size, tick_size, _) = Journal::for_style(&drawing.drawing_style).metrics();
    doc.models.clear();
    let mut fig = Figure(doc);
    {
        // Project against the source chemistry with the figure's offset and view.
        let project = models3d::projection(drawing, &model).ok_or("Cannot project this model.")?;
        let at = |p: [f64; 3]| project(p.map(|x| x as f32));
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
                let (obstacles, _) =
                    models3d::balls_and_sticks(drawing, &model).ok_or("Missing model geometry.")?;
                overlays::topology(&mut fig, &at, points, selected, obstacles, key);
            }
            Data::Current { data, iso, .. } => overlays::current(
                &mut fig,
                &at,
                Rotation::from_quaternion(rotation.map(f64::from)),
                data,
                *iso,
                key,
            ),
        }
    }
    // Shape tools default to the background layer. Critical points and
    // vector arrows must remain visible even when projected onto a bond.
    for overlay in &mut fig.0.graphics {
        overlay.layer = 1;
    }
    fig.0.models.push(model);
    models3d::require_version(&mut fig.0);
    Ok(fig.0)
}
