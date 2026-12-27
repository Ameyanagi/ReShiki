//! Reference sites that follow rotation, unlike axis-aligned drawing bounds.
use crate::{
    document::{Document, Point},
    graphics::{Graphic, GraphicKind, PathCommand},
};
use std::collections::HashSet;

/// The mean of selected visible atom sites and one stable site per drawing object.
///
/// Captions contribute their upright text's insertion point (a turning
/// caption its centre), arrows their endpoint
/// midpoint, and graphics a point in their retained affine frame. A rotation about
/// this mean leaves it fixed, so recomputing it for the next command does not move
/// the pivot. Hidden abbreviation members move with their visible anchor but do
/// not add weight. Derived drawing centroids likewise contribute no extra site.
/// A selected table contributes its affine center without weighting its contents.
/// Bounds-based layout and explicit-pivot transforms use their own centers.
pub fn center(doc: &Document, ids: &[u64]) -> Option<Point> {
    let line = crate::scene::ring_line_atoms(doc, ids);
    let expanded = doc.expand_abbreviation_selection(line.as_deref().unwrap_or(ids));
    let selected: HashSet<_> = crate::graphics::table::reference_ids(doc, &expanded)
        .into_iter()
        .collect();
    let (mut x, mut y, mut count) = (0_f64, 0_f64, 0_u64);
    let mut add = |px: f64, py: f64| {
        x += px;
        y += py;
        count += 1;
    };
    // Document order makes duplicate/reordered selection IDs immaterial.
    for atom in &doc.atoms {
        if selected.contains(&atom.id)
            && doc.atom_visible(atom.id)
            && (atom.centroid.is_empty() || atom.attachment.is_some())
        {
            add(f64::from(atom.position.x), f64::from(atom.position.y));
        }
    }
    // Text in a shape is placed by the shape, so only the shape counts.
    let held: HashSet<_> = doc
        .graphics
        .iter()
        .filter(|g| selected.contains(&g.id))
        .filter_map(|g| g.text)
        .collect();
    // The point a caption turns or moves about: upright text in a mixed
    // selection keeps its insertion point, turning text its centre.
    let only_text = super::only_text(doc, &selected);
    for caption in &doc.annotations {
        if selected.contains(&caption.id) && !held.contains(&caption.id) {
            let site = if caption.angle == 0. && !only_text {
                caption.position
            } else {
                caption.centre()
            };
            add(f64::from(site.x), f64::from(site.y));
        }
    }
    for arrow in &doc.arrows {
        if selected.contains(&arrow.id) {
            add(
                (f64::from(arrow.start.x) + f64::from(arrow.end.x)) * 0.5,
                (f64::from(arrow.start.y) + f64::from(arrow.end.y)) * 0.5,
            );
        }
    }
    for graphic in &doc.graphics {
        if selected.contains(&graphic.id) {
            let (x, y) = graphic_anchor(graphic);
            add(x, y);
        }
    }
    if count == 0 {
        return None;
    }
    let point = Point::new((x / count as f64) as f32, (y / count as f64) as f32);
    (point.x.is_finite() && point.y.is_finite()).then_some(point)
}

fn graphic_anchor(graphic: &Graphic) -> (f64, f64) {
    let (x, y) = match graphic.kind {
        GraphicKind::Symbol(_) | GraphicKind::Orbital(_) | GraphicKind::Icon => (0., 0.),
        GraphicKind::Line | GraphicKind::Curve => (0.5, 0.),
        GraphicKind::TlcPlate => graphic.tlc.as_deref().map_or((0.5, 0.5), |t| {
            (
                (1. + f64::from(t.bottom_right.x)) * 0.25,
                (1. + f64::from(t.bottom_right.y)) * 0.25,
            )
        }),
        // Legacy half arcs have a half-height frame; both forms use the ellipse center.
        GraphicKind::Arc if graphic.arc.is_none() => (0.5, 1.),
        GraphicKind::Path => {
            // These are stored local coordinates, not bounds rebuilt in world axes.
            // They remain fixed while map_positions transforms the affine frame.
            let bounds = graphic.path.iter().flat_map(PathCommand::iter_points).fold(
                None,
                |bounds: Option<(Point, Point)>, p| {
                    Some(match bounds {
                        None => (p, p),
                        Some((lo, hi)) => (
                            Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                            Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                        ),
                    })
                },
            );
            bounds
                .map(|(lo, hi)| {
                    (
                        (f64::from(lo.x) + f64::from(hi.x)) * 0.5,
                        (f64::from(lo.y) + f64::from(hi.y)) * 0.5,
                    )
                })
                .unwrap_or_default()
        }
        // A piece's frame starts at its millimetre origin; it turns about its middle.
        GraphicKind::Piece => {
            let mid = crate::equipment::placed::middle(graphic);
            return (f64::from(mid.x), f64::from(mid.y));
        }
        GraphicKind::Picture
        | GraphicKind::MoDiagram
        | GraphicKind::EnergyProfile
        | GraphicKind::PathAnimation
        | GraphicKind::Table
        | GraphicKind::Rectangle
        | GraphicKind::RoundedRectangle
        | GraphicKind::Ellipse
        | GraphicKind::Arc
        | GraphicKind::Brackets
        | GraphicKind::Parentheses
        | GraphicKind::Braces => (0.5, 0.5),
    };
    (
        f64::from(graphic.origin.x)
            + f64::from(graphic.axis_x.x) * x
            + f64::from(graphic.axis_y.x) * y,
        f64::from(graphic.origin.y)
            + f64::from(graphic.axis_x.y) * x
            + f64::from(graphic.axis_y.y) * y,
    )
}
