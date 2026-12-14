//! Condition text attached above or below a straight reaction arrow.
//!
//! The visible label is an ordinary annotation. The native link makes the
//! arrow own it: the label stays centred on its side of the arrow, and the
//! arrow is kept at least as long as its widest label plus padding. Export
//! formats that cannot retain the link still retain the text and the arrow.
use crate::document::{Annotation, Arrow, Document, Point};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// Visually above the arrow; left of a vertical arrow.
    Above,
    Below,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArrowLabel {
    pub arrow: u64,
    pub annotation: u64,
    pub side: Side,
    /// Explicit arrow-ink to text-box clearance in world units; absent is Auto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
}

pub const EXPORT_NOTICE: &str = "Condition text and arrow lengths are preserved; the links that keep labels attached to their arrows are omitted from this external format. Use a native ReShiki file to retain them.";

pub fn export_notice(doc: &Document) -> Option<String> {
    (!doc.arrow_labels.is_empty()).then(|| EXPORT_NOTICE.into())
}

/// Journal spacing, shared with assistant-composed schemes: padding at each
/// arrow end, the clearance between arrow ink and text, and the shortest
/// arrow a label resynchronises to.
struct Spacing {
    pad: f32,
    gap: f32,
    floor: f32,
}
fn spacing(doc: &Document) -> Spacing {
    let bond = doc.drawing_style.bond_length_world;
    Spacing {
        pad: bond * 0.2,
        gap: bond * 0.45,
        floor: bond * 2.8,
    }
}

/// The clearance an attached condition label uses, including the Auto default.
pub fn gap(doc: &Document, annotation: u64) -> Option<f32> {
    doc.arrow_labels
        .iter()
        .find(|l| l.annotation == annotation)
        .map(|l| l.gap.unwrap_or_else(|| spacing(doc).gap))
}

/// Set the explicit clearance, or restore Auto, without moving unrelated text.
pub fn set_gap(doc: &mut Document, annotations: &[u64], value: Option<f32>) -> Result<(), String> {
    if value.is_some_and(|v| !v.is_finite() || v < 0.) {
        return Err("Arrow gap must be a finite, nonnegative distance".into());
    }
    let mut changed = false;
    for label in &mut doc.arrow_labels {
        if annotations.contains(&label.annotation) && label.gap != value {
            label.gap = value;
            changed = true;
        }
    }
    if changed && value.is_some() {
        doc.require_version(crate::document::ARROW_LABEL_GAPS);
    }
    Ok(())
}

/// A dimension of the actual annotation box, in the arrow's local frame.
#[derive(Debug, Clone, Copy)]
pub struct GapGeometry {
    pub from: Point,
    pub to: Point,
    pub tangent: Point,
    pub half_span: f32,
}

pub fn gap_geometry(doc: &Document, annotation: u64) -> Option<GapGeometry> {
    let label = doc
        .arrow_labels
        .iter()
        .find(|l| l.annotation == annotation)?;
    let arrow = doc.arrows.iter().find(|a| a.id == label.arrow)?;
    let text = doc.annotations.iter().find(|a| a.id == annotation)?;
    let f = frame(arrow)?;
    let normal = match label.side {
        Side::Above => f.up,
        Side::Below => Point::new(-f.up.x, -f.up.y),
    };
    let across = dot(sub(centre(text), f.mid), normal);
    Some(GapGeometry {
        from: f.mid.offset(
            normal.x * half_thickness(arrow, &f),
            normal.y * half_thickness(arrow, &f),
        ),
        to: f.mid.offset(
            normal.x * (across - extent(text, normal) / 2.),
            normal.y * (across - extent(text, normal) / 2.),
        ),
        tangent: f.dir,
        half_span: extent(text, f.dir) / 2.,
    })
}

/// Explicit movement of text changes its gap. Moving its arrow, formatting the
/// text or transforming the scheme keeps the saved clearance instead.
pub fn translated(doc: &mut Document, ids: &[u64]) {
    translated_units(doc, |id| ids.contains(&id).then_some(0));
}

/// [`translated`] for several disjoint selections that each moved by their
/// own offset: `selection` names the one an object belongs to. Text that moved
/// with its arrow keeps its link as it is.
pub(crate) fn translated_units(doc: &mut Document, selection: impl Fn(u64) -> Option<usize>) {
    if doc.arrow_labels.is_empty() {
        return;
    }
    let labels = std::mem::take(&mut doc.arrow_labels);
    let mut kept = Vec::with_capacity(labels.len());
    let mut dragged = Vec::new();
    // First match by ID, as a scan would find it; built for the first drag.
    let mut index = None;
    for mut label in labels {
        let moved = selection(label.annotation);
        if moved.is_none() || moved == selection(label.arrow) {
            kept.push(label);
            continue;
        }
        let (arrows, texts) = index.get_or_insert_with(|| {
            let mut arrows = HashMap::new();
            for arrow in &doc.arrows {
                arrows.entry(arrow.id).or_insert(arrow);
            }
            let mut texts = HashMap::new();
            for text in &doc.annotations {
                texts.entry(text.id).or_insert(text);
            }
            (arrows, texts)
        });
        let Some((arrow, text)) = arrows
            .get(&label.arrow)
            .copied()
            .zip(texts.get(&label.annotation).copied())
        else {
            continue;
        };
        let Some(f) = frame(arrow) else {
            continue;
        };
        let offset = sub(centre(text), f.mid);
        let along = dot(offset, f.dir).abs();
        // Sideways escape detaches; perpendicular movement adjusts any gap.
        if along > f.len / 2. && along > extent(text, f.dir) / 2. {
            continue;
        }
        let across = dot(offset, f.up);
        label.side = if across >= 0. {
            Side::Above
        } else {
            Side::Below
        };
        let value = (across.abs() - half_thickness(arrow, &f) - extent(text, f.up) / 2.).max(0.);
        if (value - label.gap.unwrap_or_else(|| spacing(doc).gap)).abs() > 1e-4 {
            label.gap = Some(value);
        }
        dragged.push((moved, label));
    }
    // One selection after another, as separate moves would leave them.
    dragged.sort_by_key(|(moved, _)| *moved);
    let mut sides: HashSet<_> = kept.iter().map(|l| (l.arrow, l.side)).collect();
    kept.extend(
        dragged
            .into_iter()
            .map(|(_, label)| label)
            .filter(|l| sides.insert((l.arrow, l.side))),
    );
    doc.arrow_labels = kept;
    if doc.arrow_labels.iter().any(|l| l.gap.is_some()) {
        doc.require_version(crate::document::ARROW_LABEL_GAPS);
    }
}

/// Midpoint, unit direction, unit "above" normal and length of a labelable arrow.
struct Frame {
    mid: Point,
    dir: Point,
    up: Point,
    len: f32,
}
fn dot(a: Point, b: Point) -> f32 {
    a.x * b.x + a.y * b.y
}
fn sub(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}
/// Only straight, free arrows carry labels. **Straighten** keeps a control
/// point on the shaft, which still counts as straight. An arrow collapsed to
/// a point has no axis to bend away from; `layout` restores its length.
pub fn supports(arrow: &Arrow) -> bool {
    arrow.cubic.is_none()
        && !arrow.is_attached()
        && arrow.control_point().is_none_or(|c| {
            let len = arrow.start.distance(arrow.end);
            len <= 1e-3
                || ((arrow.end.x - arrow.start.x) * (c.y - arrow.start.y)
                    - (arrow.end.y - arrow.start.y) * (c.x - arrow.start.x))
                    .abs()
                    / len
                    <= 1e-3
        })
}
fn frame(arrow: &Arrow) -> Option<Frame> {
    let len = arrow.start.distance(arrow.end);
    if !supports(arrow) || len <= 1e-3 {
        return None;
    }
    Some(frame_along(
        arrow,
        Point::new(
            (arrow.end.x - arrow.start.x) / len,
            (arrow.end.y - arrow.start.y) / len,
        ),
    ))
}
fn frame_along(arrow: &Arrow, dir: Point) -> Frame {
    let len = arrow.start.distance(arrow.end);
    // Screen y points down. "Above" is up, or left for a vertical arrow, for
    // either arrow direction.
    let mut up = Point::new(dir.y, -dir.x);
    if up.y > 1e-6 || (up.y.abs() <= 1e-6 && up.x > 0.) {
        up = Point::new(-up.x, -up.y);
    }
    Frame {
        mid: arrow.start.lerp(arrow.end, 0.5),
        dir,
        up,
        len,
    }
}
/// The visual side of an unlinked object. Above is left of a predominantly
/// vertical arrow and up from any other arrow. A collapsed arrow has no side.
pub fn side_at(arrow: &Arrow, point: Point) -> Option<Side> {
    if arrow.start.distance(arrow.end) <= 1e-3 {
        return None;
    }
    let dir = sub(arrow.end, arrow.start);
    let offset = sub(point, arrow.start.lerp(arrow.end, 0.5));
    let across = dot(offset, Point::new(dir.y, -dir.x));
    let flip = if dir.y.abs() > dir.x.abs() {
        dir.y > 0.
    } else {
        dir.x < 0.
    };
    let above = if flip { across < 0. } else { across > 0. };
    Some(if above { Side::Above } else { Side::Below })
}
/// Extent of a text's turned box measured along a unit vector.
fn extent(text: &Annotation, along: Point) -> f32 {
    let (w, h) = text.size();
    let along = along.turned(Point::default(), -text.angle);
    w * along.x.abs() + h * along.y.abs()
}
fn centre(a: &Annotation) -> Point {
    let (w, h) = a.size();
    a.position.offset(w / 2., h / 2.)
}
/// Half the arrow ink's thickness across its axis, including heads.
fn half_thickness(arrow: &Arrow, frame: &Frame) -> f32 {
    let mut half: f32 = 0.;
    for path in arrow.paths() {
        let pad = path.style.width() * 0.5;
        for p in crate::graphics::flattened(&path.commands)
            .into_iter()
            .flatten()
        {
            half = half.max(dot(sub(p, frame.mid), frame.up).abs() + pad);
        }
    }
    half
}
/// The side whose slot contains this text, if any: its centre lies within the
/// arrow span, or the text spans the arrow midpoint, no further from the axis
/// than about a bond length past the attached position.
pub(crate) fn slot(doc: &Document, arrow: &Arrow, text: &Annotation) -> Option<(Side, f32)> {
    let frame = frame(arrow)?;
    let offset = sub(centre(text), frame.mid);
    let along = dot(offset, frame.dir).abs();
    if along > frame.len / 2. && along > extent(text, frame.dir) / 2. {
        return None;
    }
    let across = dot(offset, frame.up);
    let reach = half_thickness(arrow, &frame)
        + spacing(doc).gap
        + extent(text, frame.up) / 2.
        + doc.drawing_style.bond_length_world;
    if across.abs() > reach {
        return None;
    }
    let side = if across >= 0. {
        Side::Above
    } else {
        Side::Below
    };
    Some((side, across.abs()))
}

/// Labels attached to this arrow.
pub fn of(doc: &Document, arrow: u64) -> impl Iterator<Item = &ArrowLabel> {
    doc.arrow_labels.iter().filter(move |l| l.arrow == arrow)
}
fn widest(doc: &Document, arrow: u64, dir: Point) -> Option<f32> {
    of(doc, arrow)
        .filter_map(|l| doc.annotations.iter().find(|a| a.id == l.annotation))
        .map(|a| extent(a, dir))
        .reduce(f32::max)
}
/// The shortest arrow that fits its labels, and the length an arrow that
/// follows its text takes, or `None` without labels.
fn lengths(doc: &Document, arrow: u64, dir: Point) -> Option<(f32, f32)> {
    let widest = widest(doc, arrow, dir)?;
    let s = spacing(doc);
    Some((widest + 2. * s.pad, widest.max(s.floor) + 2. * s.pad))
}
/// The shortest arrow that fits its labels, or `None` without labels.
pub fn minimum_length(doc: &Document, arrow: u64) -> Option<f32> {
    let frame = frame(doc.arrows.iter().find(|a| a.id == arrow)?)?;
    lengths(doc, arrow, frame.dir).map(|(minimum, _)| minimum)
}

/// Remove links whose arrow or text is gone, or whose arrow can no longer
/// carry labels. The text itself stays.
pub fn prune(doc: &mut Document) {
    if doc.arrow_labels.is_empty() {
        return;
    }
    let arrows: HashSet<_> = doc
        .arrows
        .iter()
        .filter(|a| supports(a) && a.purpose.is_chemical())
        .map(|a| a.id)
        .collect();
    let texts: HashSet<_> = doc.annotations.iter().map(|a| a.id).collect();
    let captions: HashSet<_> = doc
        .molecule_names
        .iter()
        .map(|n| n.annotation)
        .chain(doc.property_captions.iter().filter_map(|l| l.annotation))
        .chain(doc.compound_numbers.iter().map(|n| n.annotation))
        .collect();
    doc.arrow_labels.retain(|l| {
        arrows.contains(&l.arrow)
            && texts.contains(&l.annotation)
            && !captions.contains(&l.annotation)
    });
}

/// Called in the same transaction as every edit, after `before`:
/// 1. Text dragged on its own re-snaps within its slot, changes side, or
///    detaches once it leaves both slots.
/// 2. New or moved text dropped into a free slot of an unchanged arrow attaches.
/// 3. Each labelled arrow is lengthened to fit, follows edited text when it
///    was fitted to it, and its labels are centred on their sides.
pub fn reconcile(doc: &mut Document, before: &Document) {
    prune(doc);
    if doc.arrows.is_empty() {
        return;
    }
    let old_arrows: HashMap<u64, (Point, Point)> = before
        .arrows
        .iter()
        .map(|a| (a.id, (a.start, a.end)))
        .collect();
    // Saved box corner and centre for every annotation that existed before the
    // edit. Comparing both tells a centre-preserving text resize apart from an
    // explicit move: a resize keeps the centre (rotated or compound text) or
    // the corner (plain text), so at most one of the two changes, while a move
    // shifts both. Only a genuine move makes existing text attachable again.
    let old_boxes: HashMap<u64, (Point, Point)> = before
        .annotations
        .iter()
        .map(|a| (a.id, (a.position, centre(a))))
        .collect();
    let arrow_unchanged = |doc: &Document, id: u64| {
        doc.arrows
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| old_arrows.get(&id) == Some(&(a.start, a.end)))
    };
    let moved = |a: &Annotation| match old_boxes.get(&a.id) {
        // Brand-new text is always a candidate.
        None => true,
        // Existing text moved only when its corner and centre both shifted; a
        // resize preserves one of them, and float rounding leaves a preserved
        // centre within a hair of the saved one.
        Some(&(old_position, old_centre)) => {
            old_position != a.position && centre(a).distance(old_centre) > 1e-3
        }
    };
    // Explicit text moves are handled by `translated`, shared with the canvas
    // preview. Other edits preserve the saved side and clearance.
    // 2. Newly dropped or typed text.
    let attached: HashSet<_> = doc.arrow_labels.iter().map(|l| l.annotation).collect();
    let captions: HashSet<_> = doc
        .molecule_names
        .iter()
        .map(|n| n.annotation)
        .chain(doc.property_captions.iter().filter_map(|l| l.annotation))
        .chain(doc.compound_numbers.iter().map(|n| n.annotation))
        .chain(doc.graphics.iter().filter_map(|g| g.text))
        .collect();
    let candidates: Vec<u64> = doc
        .annotations
        .iter()
        .filter(|a| {
            !attached.contains(&a.id)
                && !captions.contains(&a.id)
                && !a.text.trim().is_empty()
                && moved(a)
        })
        .map(|a| a.id)
        .collect();
    if candidates.is_empty() && doc.arrow_labels.is_empty() {
        return;
    }
    // Illustration arrows never take condition text.
    let stable: HashSet<u64> = doc
        .arrows
        .iter()
        .filter(|a| a.purpose.is_chemical())
        .map(|a| a.id)
        .filter(|id| arrow_unchanged(doc, *id))
        .collect();
    let Ok(owners) = crate::graphics::table::Membership::new(doc) else {
        return;
    };
    for id in candidates {
        let Some(text) = doc.annotations.iter().find(|a| a.id == id) else {
            continue;
        };
        let best = doc
            .arrows
            .iter()
            .filter(|a| stable.contains(&a.id))
            .filter(|a| {
                owners.cell_of(a.id) == owners.cell_of(id)
                    || (!old_boxes.contains_key(&id) && owners.cell_of(id).is_none())
            })
            .filter_map(|a| slot(doc, a, text).map(|(side, distance)| (a.id, side, distance)))
            .filter(|(arrow, side, _)| {
                !doc.arrow_labels
                    .iter()
                    .any(|l| l.arrow == *arrow && l.side == *side)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((arrow, side, _)) = best {
            // Only a newly authored, unowned caption inherits its holder.
            // Existing text keeps its explicit cell even when dragged nearby.
            if crate::graphics::table::inherit_attachment(before, doc, &[id], &[arrow]).is_err() {
                continue;
            }
            doc.arrow_labels.push(ArrowLabel {
                arrow,
                annotation: id,
                side,
                gap: None,
            });
        }
    }
    // 3. Length and placement.
    let mut arrows: Vec<u64> = doc.arrow_labels.iter().map(|l| l.arrow).collect();
    arrows.sort_unstable();
    arrows.dedup();
    for id in arrows {
        layout(doc, before, id);
    }
}

fn layout(doc: &mut Document, before: &Document, id: u64) {
    let Some(arrow) = doc.arrows.iter().find(|a| a.id == id).cloned() else {
        return;
    };
    let old = before.arrows.iter().find(|a| a.id == id);
    let old_frame = old.and_then(frame);
    // An end dragged onto the other keeps the previous direction.
    let Some(f) = frame(&arrow).or_else(|| old_frame.as_ref().map(|o| frame_along(&arrow, o.dir)))
    else {
        return;
    };
    let Some((minimum, fitted)) = lengths(doc, id, f.dir) else {
        return;
    };
    // Edited text resynchronises an arrow that was fitted to its labels:
    // one at its follow length keeps following, one at its minimum keeps
    // hugging the text. Other arrows only grow.
    let edited = of(doc, id).any(|l| {
        let now = doc.annotations.iter().find(|a| a.id == l.annotation);
        let then = before.annotations.iter().find(|a| a.id == l.annotation);
        now.zip(then)
            .is_some_and(|(a, b)| a.text != b.text || a.format != b.format)
    });
    let mut target = f.len;
    if edited
        && let Some((o, (old_minimum, old_fitted))) = old_frame
            .as_ref()
            .and_then(|o| lengths(before, id, o.dir).map(|l| (o, l)))
    {
        let near = |a: f32, b: f32| (a - b).abs() <= doc.drawing_style.bond_length_world * 0.01;
        if near(o.len, old_fitted) {
            target = fitted;
        } else if near(o.len, old_minimum) {
            target = minimum;
        }
    }
    let target = target.max(minimum);
    if (target - f.len).abs() > 1e-4 {
        // Keep the end the user did not drag, or the midpoint otherwise.
        let (start, end) = match old {
            Some(o) if o.start == arrow.start && o.end != arrow.end => (
                arrow.start,
                arrow.start.offset(f.dir.x * target, f.dir.y * target),
            ),
            Some(o) if o.end == arrow.end && o.start != arrow.start => (
                arrow.end.offset(-f.dir.x * target, -f.dir.y * target),
                arrow.end,
            ),
            _ => (
                f.mid.offset(-f.dir.x * target / 2., -f.dir.y * target / 2.),
                f.mid.offset(f.dir.x * target / 2., f.dir.y * target / 2.),
            ),
        };
        if let Some(a) = doc.arrows.iter_mut().find(|a| a.id == id) {
            a.start = start;
            a.end = end;
            // A straightened arrow keeps its control on the shaft.
            if a.control.is_some() {
                a.control = Some(start.lerp(end, 0.5));
            }
        }
    }
    place_labels(doc, id, false);
}

fn place_labels(doc: &mut Document, id: u64, reopening: bool) {
    let Some(arrow) = doc.arrows.iter().find(|a| a.id == id) else {
        return;
    };
    let Some(f) = frame(arrow) else {
        return;
    };
    let ink = half_thickness(arrow, &f);
    let placements: Vec<(u64, Point)> = of(doc, id)
        .filter_map(|l| {
            let text = doc.annotations.iter().find(|a| a.id == l.annotation)?;
            let size = text.size();
            let normal = match l.side {
                Side::Above => f.up,
                Side::Below => Point::new(-f.up.x, -f.up.y),
            };
            let distance =
                ink + l.gap.unwrap_or_else(|| spacing(doc).gap) + extent(text, normal) / 2.;
            let centre = f.mid.offset(normal.x * distance, normal.y * distance);
            Some((l.annotation, centre.offset(-size.0 / 2., -size.1 / 2.)))
        })
        .collect();
    for (annotation, position) in placements {
        if let Some(text) = doc.annotations.iter_mut().find(|a| a.id == annotation) {
            // A translated native copy can differ from recomputed coordinates
            // by one f32 rounding step. Keep exact saved coordinates when they
            // already realize the declared gap, avoiding drift on reopen.
            if !reopening
                || !position.x.is_finite()
                || !position.y.is_finite()
                || (text.position.x - position.x).abs() > 1e-4
                || (text.position.y - position.y).abs() > 1e-4
            {
                text.position = position;
            }
        }
    }
}

/// Custom clearances are authoritative on reopen; old Auto-only files keep
/// their existing load behavior. No geometry has to be inferred from positions.
pub fn restore_custom_gaps(doc: &mut Document) {
    let arrows: HashSet<_> = doc
        .arrow_labels
        .iter()
        .filter(|l| l.gap.is_some())
        .map(|l| l.arrow)
        .collect();
    for id in arrows {
        place_labels(doc, id, true);
    }
}

pub fn validate(doc: &Document) -> Result<(), String> {
    let mut texts = HashSet::new();
    let mut sides = HashSet::new();
    for label in &doc.arrow_labels {
        if label.gap.is_some_and(|gap| !gap.is_finite() || gap < 0.) {
            return Err("Invalid arrow label gap".into());
        }
        if label.gap.is_some() && doc.version < crate::document::ARROW_LABEL_GAPS {
            return Err("Custom arrow label gaps require document version 31".into());
        }
        if !texts.insert(label.annotation)
            || !sides.insert((label.arrow, label.side))
            || !doc.annotations.iter().any(|a| a.id == label.annotation)
            || crate::molecule_names::is_caption(doc, label.annotation)
            || doc
                .compound_numbers
                .iter()
                .any(|n| n.annotation == label.annotation)
            || !doc
                .arrows
                .iter()
                .any(|a| a.id == label.arrow && supports(a))
        {
            return Err("Invalid arrow condition label".into());
        }
    }
    Ok(())
}

/// Copying an arrow also copies its labels.
pub fn include_labels(doc: &Document, ids: &mut HashSet<u64>) {
    for label in &doc.arrow_labels {
        if ids.contains(&label.arrow) {
            ids.insert(label.annotation);
        }
    }
}

/// `ids` plus the labels their arrows own, for Delete and Cut: an arrow takes
/// its condition text with it, as Copy does.
pub fn with_labels(doc: &Document, ids: &[u64]) -> Vec<u64> {
    let mut all = ids.to_vec();
    for label in &doc.arrow_labels {
        if ids.contains(&label.arrow) && !all.contains(&label.annotation) {
            all.push(label.annotation);
        }
    }
    all
}

#[cfg(test)]
mod tests;
