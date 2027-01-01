//! Session-only NMR assignments. These labels never enter the chemical graph,
//! persistent atom labels, the retained document scene or figure exports.
use super::overlay::{ACCENT, nearest_point, padded, segment_crosses};
use super::{Camera, World, layered, rgb};
use iced::widget::canvas::{Path, Stroke, Text};
use iced::{Point, Rectangle, Size, Vector};
use reshiki::document::Document;
use reshiki::nmr::Report;
use reshiki::scene::Primitive;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LabelMode {
    #[default]
    Atom,
    Shift,
    Both,
}
impl LabelMode {
    /// The label text scripts write with the same choice.
    pub(crate) fn format(self) -> reshiki::nmr::LabelFormat {
        match self {
            Self::Atom => reshiki::nmr::LabelFormat::Numbers,
            Self::Shift => reshiki::nmr::LabelFormat::Ppm,
            Self::Both => reshiki::nmr::LabelFormat::Both,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Context<'a> {
    pub report: &'a Report,
    pub mode: LabelMode,
    /// Sorted supported owners retained in the report's presentation.
    pub supported: Option<&'a [u64]>,
}
impl<'a> Context<'a> {
    pub(super) fn supported_ids(self) -> Vec<u64> {
        self.report
            .rows
            .iter()
            .filter(|row| row.shift().is_some())
            .map(|row| row.atom_id)
            .collect()
    }

    pub(super) fn marker_ids(self) -> std::borrow::Cow<'a, [u64]> {
        if let Some(ids) = self.supported {
            return std::borrow::Cow::Borrowed(ids);
        }
        let mut ids = self.supported_ids();
        ids.sort_unstable();
        ids.dedup();
        std::borrow::Cow::Owned(ids)
    }
}
#[derive(Debug, PartialEq)]
pub(crate) struct Assignment {
    pub atom_id: u64,
    pub anchor: Point,
    pub bounds: Rectangle,
    pub text: String,
    pub leader: bool,
}

const TEXT_SIZE: f32 = 11.;
const TEXT_HEIGHT: f32 = TEXT_SIZE * 1.3;
const MAX_WIDTHS: usize = 512;

#[derive(Default)]
pub(super) struct WidthMemo {
    widths: HashMap<String, f32>,
}

impl WidthMemo {
    fn width(&mut self, text: &str) -> f32 {
        if let Some(&width) = self.widths.get(text) {
            return width;
        }
        let width = crate::app::text_width(text, TEXT_SIZE);
        if self.widths.len() == MAX_WIDTHS {
            self.widths.clear();
        }
        self.widths.insert(text.to_owned(), width);
        width
    }
}

#[cfg(test)]
pub(crate) fn placements(
    doc: &Document,
    context: Context<'_>,
    camera: Camera,
    bounds: Rectangle,
) -> Vec<Assignment> {
    Ink::new(doc, &reshiki::scene::primitives(doc)).placements(
        context,
        camera,
        bounds,
        &mut WidthMemo::default(),
    )
}

/// World coordinates stay valid through camera and label-mode changes. Only
/// the collision search and the fixed-size labels depend on screen space.
pub(super) struct Ink {
    anchors: HashMap<u64, World>,
    sites: Vec<(World, Option<(World, World)>)>,
    segments: Vec<(World, World, f32)>,
}

impl Ink {
    pub(super) fn new(doc: &Document, scene: &[Primitive]) -> Self {
        let hidden = reshiki::models3d::hidden_atom_ids(doc);
        let drawn = doc.abbreviation_render_copy();
        let drawn = reshiki::scene::label_view(&drawn);
        let doc = drawn.as_ref();
        let labels = reshiki::scene::LabelInk::new(doc);
        let mut anchors = HashMap::new();
        let mut sites = Vec::new();
        for atom in &doc.atoms {
            if hidden.contains(&atom.id) {
                continue;
            }
            if doc.atom_visible(atom.id) {
                anchors.insert(atom.id, atom.position);
                // A ring centre holds a line end, not an atom to avoid.
                if atom.attachment.is_none() || !reshiki::attachments::hidden(atom, doc) {
                    sites.push((atom.position, labels.bounds(atom)));
                }
            } else if let Some(group) = doc.abbreviation_containing(atom.id)
                && !hidden.contains(&group.anchor)
                && let Some(anchor) = doc.atom(group.anchor)
            {
                anchors.insert(atom.id, anchor.position);
            }
        }
        // Bond centre lines keep labels out of filled bold and wedge bonds.
        let segments = doc
            .bonds
            .iter()
            .filter(|b| {
                !hidden.contains(&b.a) && !hidden.contains(&b.b) && doc.bond_visible(b.a, b.b)
            })
            .filter_map(|b| {
                Some((
                    *anchors.get(&doc.abbreviation_endpoint(b.a, b.b))?,
                    *anchors.get(&doc.abbreviation_endpoint(b.b, b.a))?,
                    doc.drawing_style.line_width(),
                ))
            })
            .collect();
        let mut ink = Self {
            anchors,
            sites,
            segments,
        };
        ink.add_strokes(scene, World::default());
        ink
    }

    /// Include the painted rails and outlines of styled bonds. A moving
    /// selection can reuse its source strokes with a world-space translation.
    pub(super) fn add_strokes(&mut self, scene: &[Primitive], shift: World) {
        let mut line = |a: World, b: World, width| {
            self.segments.push((
                a.offset(shift.x, shift.y),
                b.offset(shift.x, shift.y),
                width,
            ));
        };
        'stroke: for mut primitive in scene {
            while let Primitive::Opacity {
                alpha,
                primitive: inner,
            } = primitive
            {
                if *alpha <= 0. {
                    continue 'stroke;
                }
                primitive = inner;
            }
            match primitive {
                Primitive::Line(a, b, w) => line(*a, *b, *w),
                Primitive::Path {
                    commands, style, ..
                } => {
                    for path in reshiki::graphics::flattened(commands) {
                        for (&a, &b) in path.iter().zip(path.iter().skip(1)) {
                            line(a, b, style.width());
                        }
                    }
                }
                Primitive::Polygon(points) => {
                    for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
                        line(a, b, 0.);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn placements(
        &self,
        context: Context<'_>,
        camera: Camera,
        bounds: Rectangle,
        widths: &mut WidthMemo,
    ) -> Vec<Assignment> {
        let mut occupied: Vec<_> = self
            .sites
            .iter()
            .map(|&(point, label)| {
                if let Some((lo, hi)) = label {
                    let lo = camera.screen(lo, bounds);
                    let hi = camera.screen(hi, bounds);
                    Rectangle {
                        x: lo.x - 5.,
                        y: lo.y - 5.,
                        width: hi.x - lo.x + 10.,
                        height: hi.y - lo.y + 10.,
                    }
                } else {
                    let point = camera.screen(point, bounds);
                    Rectangle {
                        x: point.x - 7.,
                        y: point.y - 7.,
                        width: 14.,
                        height: 14.,
                    }
                }
            })
            .collect();
        let bonds: Vec<_> = self
            .segments
            .iter()
            .copied()
            .map(|(a, b, width)| {
                (
                    camera.screen(a, bounds),
                    camera.screen(b, bounds),
                    width * camera.zoom / 2.,
                )
            })
            .collect();
        let mut result = Vec::new();
        for row in &context.report.rows {
            let Some(shift) = row.shift() else {
                continue;
            };
            let Some(&anchor) = self.anchors.get(&row.atom_id) else {
                continue;
            };
            let anchor = camera.screen(anchor, bounds);
            if !anchor.x.is_finite()
                || !anchor.y.is_finite()
                || !Rectangle::with_size(bounds.size()).contains(anchor)
            {
                continue;
            }
            let text = reshiki::nmr::label_text(
                context.mode.format(),
                row.atom_id,
                shift,
                context.report.nucleus.decimals(),
            );
            // The nucleus and unresolved-H/abbreviation ownership remain in the
            // report and accessible site descriptions, rather than every label.
            let size = Size::new(
                widths.width(&text).min((bounds.width - 8.).max(1.)),
                TEXT_HEIGHT,
            );
            let mut best = None;
            for distance in [8., 18., 32., 48., 64.] {
                for offset in [
                    Vector::new(distance, -size.height - distance),
                    Vector::new(distance, distance),
                    Vector::new(-size.width - distance, -size.height - distance),
                    Vector::new(-size.width - distance, distance),
                    Vector::new(-size.width / 2., -size.height - distance),
                    Vector::new(-size.width / 2., distance),
                    Vector::new(distance, -size.height / 2.),
                    Vector::new(-size.width - distance, -size.height / 2.),
                ] {
                    let point = anchor + offset;
                    let rect = Rectangle {
                        x: point.x.clamp(4., (bounds.width - size.width - 4.).max(4.)),
                        y: point
                            .y
                            .clamp(4., (bounds.height - size.height - 4.).max(4.)),
                        ..Rectangle::with_size(size)
                    };
                    let collisions = occupied
                        .iter()
                        .filter(|other| padded(rect, 2.).intersects(other))
                        .count();
                    let crossings = bonds
                        .iter()
                        .filter(|&&(a, b, half_width)| {
                            segment_crosses(padded(rect, half_width + 1.), a, b)
                        })
                        .count();
                    let score = collisions as f32 * 10_000.
                        + crossings as f32 * 1_000.
                        + anchor.distance(rect.center());
                    if best.is_none_or(|(_, previous)| score < previous) {
                        best = Some((rect, score));
                    }
                }
            }
            if let Some((rect, _)) = best {
                occupied.push(rect);
                result.push(Assignment {
                    atom_id: row.atom_id,
                    anchor,
                    bounds: rect,
                    text,
                    leader: anchor.distance(nearest_point(rect, anchor)) > 22.,
                });
            }
        }
        result
    }
}

pub(super) fn draw_assignments(
    frame: &mut layered::Frame<'_>,
    selected: &[u64],
    assignments: &[Assignment],
) {
    for assignment in assignments {
        frame.reserve_overlay(assignment.bounds);
        let selected = selected.contains(&assignment.atom_id);
        let color = if selected { rgb([19, 105, 89]) } else { ACCENT };
        // Close labels need no callout. A displaced crowded label still
        // indicates its real atom or visible abbreviation anchor.
        if assignment.leader {
            frame.stroke(
                &Path::line(
                    assignment.anchor,
                    nearest_point(assignment.bounds, assignment.anchor),
                ),
                Stroke::default()
                    .with_width(0.7)
                    .with_color(color.scale_alpha(0.45)),
            );
        }
        frame.fill_text(Text {
            content: assignment.text.clone(),
            position: assignment.bounds.position(),
            size: TEXT_SIZE.into(),
            color,
            font: iced::Font::with_name(reshiki::style::ui_font_family()),
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod tests;
