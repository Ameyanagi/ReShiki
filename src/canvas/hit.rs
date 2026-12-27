//! Hit testing: which objects a pointer position or region selects, and where a drawn bond attaches.

use super::{Document, Tool, World};
use iced::Vector;
use reshiki::chains::BondDrawing;
mod spectrum;
use spectrum::spectrum_at;
pub(super) use spectrum::{SpectrumFrame, spectrum_frames};
mod table;
use table::CellClips;
mod target_cache;
pub(super) use target_cache::{BondTarget, BondTargetCache};
pub(super) type CaptionSizes = [std::cell::OnceCell<(f32, f32)>];
#[cfg(test)]
mod caption_tests;

pub(super) fn region_selection(
    doc: &Document,
    selected: &[u64],
    polygon: &[World],
    mods: iced::keyboard::Modifiers,
) -> Vec<u64> {
    let hits = doc.expand_groups(&reshiki::selection_region::objects(doc, polygon));
    if mods.alt() {
        reshiki::selection_region::combine(selected, &hits, false, true)
    } else if mods.shift() {
        reshiki::selection_region::toggle(selected, &hits)
    } else {
        hits
    }
}

/// Bonds are manipulated through their two endpoint atoms; they have no separate ID.
pub(super) fn hit_selection(doc: &Document, p: World, r: f32) -> Vec<u64> {
    selection_hit(doc, p, r).ids
}

pub(super) fn selection_hit(doc: &Document, p: World, r: f32) -> SelectionHit {
    selection_with_orbital(doc, p, r, foreground_orbital(doc))
}

fn selection_with_orbital(doc: &Document, p: World, r: f32, foreground: bool) -> SelectionHit {
    let indicators = reshiki::atom_labels::indicators(doc);
    hit_selection_with_object(doc, p, r, None, &indicators, |clips| {
        hit_object_with_cycles(
            doc,
            (p, r),
            foreground,
            clips,
            HitGeometry::default(),
            |g| reshiki::cycles::hit(doc, g, p, r),
        )
    })
}

/// A bond that owns the selection hit, before groups widen the picked IDs.
pub(crate) fn selected_bond_at(doc: &Document, p: World, r: f32) -> Option<(u64, u64)> {
    match selection_hit(doc, p, r).target {
        Some(SelectionTarget::Bond(a, b)) => Some((a, b)),
        _ => None,
    }
}

pub(crate) fn selected_model_at(doc: &Document, p: World, r: f32) -> Option<u64> {
    if doc.models.is_empty() {
        return None;
    }
    selection_hit(doc, p, r).model()
}

#[cfg(test)]
pub(super) fn hit_selection_with_orbital(
    doc: &Document,
    p: World,
    r: f32,
    foreground_orbital: bool,
) -> Vec<u64> {
    selection_with_orbital(doc, p, r, foreground_orbital).ids
}

/// Retained hover geometry uses the same drawing snapshot as the canvas scene.
pub(super) fn hit_selection_cached(
    doc: &Document,
    p: World,
    r: f32,
    cache: &mut super::cache::SceneCache,
) -> Vec<u64> {
    selection_hit_cached(doc, p, r, cache).ids
}

pub(super) fn selection_hit_cached(
    doc: &Document,
    p: World,
    r: f32,
    cache: &mut super::cache::SceneCache,
) -> SelectionHit {
    let foreground_orbital = cache.foreground_orbital(doc);
    // Moving, turning and drawing a hover all ask about the same point.
    // Compare after synchronizing the document, mesh and font generations.
    if let Some((point, radius, hit)) = &cache.model_hit
        && *point == p
        && *radius == r
    {
        return hit.clone();
    }
    let captions = cache.caption_sizes(doc);
    let spectra = cache.spectrum_frames(doc);
    let frames = (!doc.models.is_empty()).then(|| cache.model_frames(doc));
    let indicators = cache
        .hit_indicators
        .get_or_insert_with(|| reshiki::atom_labels::indicators(doc).into())
        .clone();
    let hit = hit_selection_with_object(doc, p, r, frames.as_deref(), &indicators, |clips| {
        hit_object_with_cycles(
            doc,
            (p, r),
            foreground_orbital,
            clips,
            HitGeometry {
                captions: captions.as_deref(),
                spectra: Some(&spectra),
                models: frames.as_deref(),
            },
            |graphic| cache.cycle_hit(doc, graphic, p, r),
        )
    });
    if frames.is_some() {
        cache.model_hit = Some((p, r, hit.clone()));
    }
    hit
}

/// What the eyedropper found under a click: the kind of object whose own
/// color answers for the sampled stroke or fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
    /// A graphic shape; its style's line or inside answers.
    Graphic(u64),
    /// A bond between two atoms; the bond's ink answers.
    Bond(u64, u64),
    /// A caption (text annotation); its text color, or the stroke or fill of
    /// a background it paints, answers.
    Caption(u64),
    /// An arrow; its style's color answers.
    Arrow(u64),
    /// Use the displayed color of an atom label.
    Atom(u64),
    /// A model or spectrum uses the document ink.
    Object,
    /// Bare canvas: the document background answers.
    Canvas,
}

/// The object an armed eyedropper clicked, resolved through the ordinary
/// selection hit test at `at` within `radius` world units. Pixel blending
/// and transparency are approximated: the object's resolved color is the
/// sample, which is exact for solid fills.
pub(crate) fn probe_at(doc: &Document, at: World, radius: f32) -> Probe {
    let hit = selection_hit(doc, at, radius);
    match hit.drawing_target() {
        Some(SelectionTarget::Bond(a, b)) => Probe::Bond(a, b),
        Some(SelectionTarget::Item(id)) if doc.graphics.iter().any(|g| g.id == id) => {
            Probe::Graphic(id)
        }
        Some(SelectionTarget::Item(id)) if doc.annotations.iter().any(|a| a.id == id) => {
            Probe::Caption(id)
        }
        Some(SelectionTarget::Item(id)) if doc.arrows.iter().any(|a| a.id == id) => {
            Probe::Arrow(id)
        }
        // The remaining individual drawing items are atoms.
        Some(SelectionTarget::Item(id)) => Probe::Atom(id),
        _ if hit.ids.is_empty() => Probe::Canvas,
        _ => Probe::Object,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionTarget {
    Item(u64),
    Bond(u64, u64),
    Ring(u64),
    Model(u64),
    Spectrum { curve: u64, group: u64 },
}

impl SelectionTarget {
    pub(super) fn fragment_atom(self, doc: &Document) -> Option<u64> {
        match self {
            Self::Item(id) if doc.atom(id).is_some() => Some(id),
            Self::Bond(a, _) | Self::Ring(a) => Some(a),
            _ => None,
        }
    }

    pub(super) fn matches_shift_click(self, other: Self) -> bool {
        self == other
            || matches!((self, other),
                (Self::Item(id), Self::Bond(a, b)) | (Self::Bond(a, b), Self::Item(id))
                    if id == a || id == b
            )
    }
}

#[derive(Clone, Default)]
pub(super) struct SelectionHit {
    pub(super) ids: Vec<u64>,
    target: Option<SelectionTarget>,
}

impl SelectionHit {
    /// Model hits use the model's own double-click handling.
    pub(super) fn drawing_target(&self) -> Option<SelectionTarget> {
        match self.target {
            Some(SelectionTarget::Model(_)) => None,
            Some(SelectionTarget::Bond(a, b)) if a > b => Some(SelectionTarget::Bond(b, a)),
            Some(target) => Some(target),
            // Atom and object IDs are unique across the drawing.
            None => self.ids.first().copied().map(SelectionTarget::Item),
        }
    }

    pub(super) fn model(&self) -> Option<u64> {
        match self.target {
            Some(SelectionTarget::Model(id)) => Some(id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum ObjectHit {
    Ink(u64),
    Bond(u64, u64),
    Spectrum { curve: u64, group: u64 },
}

fn hit_selection_with_object(
    doc: &Document,
    p: World,
    r: f32,
    frames: Option<&ModelFrames>,
    indicators: &[reshiki::atom_labels::Indicator],
    object: impl FnOnce(&CellClips<'_>) -> Option<ObjectHit>,
) -> SelectionHit {
    let clips = CellClips::new(doc);
    if let Some(i) = indicators.iter().find(|i| {
        (p.x - i.center.x).abs() < i.width / 2. + r
            && (p.y - i.center.y).abs() < i.height / 2. + r
            && i.owner.drawn(doc)
            && indicator_allowed(i.owner, |id| {
                clips.is_empty()
                    || reshiki::scene::label_ink_boxes(&i.primitives())
                        .into_iter()
                        .any(|(lo, hi)| clips.box_hit(id, lo, hi, p, r))
            })
    }) {
        let (ids, target) = match i.owner {
            reshiki::atom_labels::Owner::Number(id)
            | reshiki::atom_labels::Owner::Mapping(id)
            | reshiki::atom_labels::Owner::AtomStereo(id)
            | reshiki::atom_labels::Owner::StereoGroup(id) => (vec![id], None),
            reshiki::atom_labels::Owner::BondStereo(a, b) => {
                (vec![a, b], Some(SelectionTarget::Bond(a, b)))
            }
        };
        return SelectionHit { ids, target };
    }
    let object = object(&clips);
    // A 3D model selects its whole molecule. It is painted above molecules and
    // background graphics, below arrows, text and foreground graphics.
    if let Some(atoms) = model_frame_hit(doc, p, &clips, frames)
        && !object.is_some_and(|hit| matches!(hit, ObjectHit::Ink(id) if above_models(doc, id)))
    {
        return SelectionHit {
            target: atoms.first().copied().map(SelectionTarget::Model),
            ids: atoms,
        };
    }
    match object {
        Some(ObjectHit::Ink(id)) => SelectionHit {
            ids: vec![id],
            target: None,
        },
        Some(ObjectHit::Bond(a, b)) => SelectionHit {
            ids: vec![a, b],
            target: Some(SelectionTarget::Bond(a, b)),
        },
        Some(ObjectHit::Spectrum { curve, group }) => SelectionHit {
            ids: vec![curve],
            target: Some(SelectionTarget::Spectrum { curve, group }),
        },
        None => SelectionHit::default(),
    }
}
pub(super) fn above_models(doc: &Document, id: u64) -> bool {
    doc.arrows.iter().any(|a| a.id == id)
        || doc.annotations.iter().any(|a| a.id == id)
        || doc.graphics.iter().any(|g| g.id == id && g.layer >= 0)
}
/// Use the same attachment resolution for the drag preview and committed bond.
/// Excluding the source lets short drags grow a bond rather than snap to themselves.
#[cfg(test)]
pub(super) fn bond_target(
    doc: &Document,
    start: World,
    end: World,
    source: Option<u64>,
    radius: f32,
) -> (World, Option<u64>) {
    bond_target_with(doc, start, end, source, radius, BondDrawing::default())
}
pub(super) fn bond_target_with(
    doc: &Document,
    start: World,
    end: World,
    source: Option<u64>,
    radius: f32,
    drawing: BondDrawing,
) -> (World, Option<u64>) {
    let plane = source.and_then(|id| plane_endpoint(doc, id, end, drawing));
    let (snapped, pointer, near_snap) =
        bond_targets(doc, start, end, source, radius, drawing, plane);
    match pointer.or(near_snap) {
        Some((position, id)) => (position, Some(id)),
        None => (snapped, None),
    }
}
/// The free endpoint, the atom under the pointer and the atom at the snapped
/// endpoint, each as (position, id).
type BondTargets = (World, Option<(World, u64)>, Option<(World, u64)>);
fn bond_targets(
    doc: &Document,
    start: World,
    end: World,
    source: Option<u64>,
    radius: f32,
    mut drawing: BondDrawing,
    plane: Option<reshiki::projection::growth::Endpoint>,
) -> BondTargets {
    let clips = CellClips::new(doc);
    let origin = source.and_then(|id| doc.atom(id));
    if origin.is_some_and(|a| !a.centroid.is_empty()) {
        // A centre-to-metal contact often extends beyond the ring radius.
        // A normal fixed length can land exactly on a member atom instead.
        drawing.fixed_length = false;
    }
    let nearest = |p: World| {
        doc.atoms
            .iter()
            .filter(|a| {
                Some(a.id) != source
                    && a.position.distance(p) < radius
                    && doc.atom_drawn(a.id)
                    && clips.allows(a.id, p)
                    && clips.point_visible(a.id, a.position)
                    && !origin.is_some_and(|o| {
                        o.attachment.is_some()
                            && (o.centroid.contains(&a.id) || !a.centroid.is_empty())
                    })
                    && !(a.attachment.is_some()
                        && source.is_some_and(|id| a.centroid.contains(&id)))
            })
            .min_by(|a, b| a.position.distance(p).total_cmp(&b.position.distance(p)))
    };
    let snapped = plane
        .map(|p| p.position)
        .unwrap_or_else(|| drawing.endpoint(start, end));
    let target = |p: World| nearest(p).map(|atom| (atom.position, atom.id));
    (snapped, target(end), target(snapped))
}
/// A caption must own the hit and the pointer must be on its ink, without padding.
pub fn bond_text_at(doc: &Document, p: World, radius: f32) -> Option<u64> {
    bond_text_at_with_captions((doc, None), p, radius)
}

fn bond_text_at_with_captions(
    (doc, captions): (&Document, Option<&CaptionSizes>),
    p: World,
    radius: f32,
) -> Option<u64> {
    let clips = CellClips::new(doc);
    let id = hit_object_in_cells(doc, p, radius, foreground_orbital(doc), &clips, captions)?;
    let annotation = doc.annotations.iter().find(|a| a.id == id)?;
    clips.annotation_ink_contains(annotation, p).then_some(id)
}

/// An atom under the pointer wins, then a caption under the pointer, then an
/// atom at the snapped endpoint: a fixed length never redirects a drop that
/// lands on caption ink.
#[cfg(test)]
pub(super) fn bond_target_with_text(
    doc: &Document,
    start: World,
    end: World,
    source: (Option<u64>, Option<u64>),
    radius: f32,
    drawing: BondDrawing,
    tool: Tool,
) -> Result<(World, Option<u64>, Option<u64>), String> {
    let plane = source
        .0
        .and_then(|id| plane_endpoint(doc, id, end, drawing));
    bond_target_with_plane(
        (doc, None),
        (start, end),
        source,
        radius,
        drawing,
        tool,
        plane,
    )
}

fn bond_target_with_plane(
    (doc, captions): (&Document, Option<&CaptionSizes>),
    points: (World, World),
    source: (Option<u64>, Option<u64>),
    radius: f32,
    drawing: BondDrawing,
    tool: Tool,
    plane: Option<reshiki::projection::growth::Endpoint>,
) -> Result<(World, Option<u64>, Option<u64>), String> {
    let (start, end) = points;
    let (snapped, pointer, near_snap) =
        bond_targets(doc, start, end, source.0, radius, drawing, plane);
    if pointer.is_none()
        && tool.bonds_from_text()
        && let Some(id) = bond_text_at_with_captions((doc, captions), end, radius)
            .filter(|id| Some(*id) != source.1)
    {
        if let Some(reason) = reshiki::atom_text::text_atom_refusal(doc, id) {
            return Err(reason);
        }
        if let Some(position) = reshiki::atom_text::text_atom_position(doc, id) {
            return Ok((position, None, Some(id)));
        }
    }
    Ok(match pointer.or(near_snap) {
        Some((position, id)) => (position, Some(id), None),
        None => (snapped, None, None),
    })
}

pub(super) fn plane_endpoint(
    doc: &Document,
    id: u64,
    cursor: World,
    drawing: BondDrawing,
) -> Option<reshiki::projection::growth::Endpoint> {
    reshiki::projection::growth::Plane::at(doc, id)?.endpoint(cursor, drawing)
}
pub fn hit_object(doc: &Document, p: World, r: f32) -> Option<u64> {
    hit_object_with_orbital(doc, p, r, foreground_orbital(doc))
}

pub(super) fn foreground_orbital(doc: &Document) -> bool {
    doc.graphics
        .iter()
        .any(|g| g.layer >= 0 && matches!(g.kind, reshiki::graphics::GraphicKind::Orbital(_)))
}

fn hit_object_with_orbital(
    doc: &Document,
    p: World,
    r: f32,
    foreground_orbital: bool,
) -> Option<u64> {
    hit_object_in_cells(doc, p, r, foreground_orbital, &CellClips::new(doc), None)
}

fn hit_object_in_cells(
    doc: &Document,
    p: World,
    r: f32,
    foreground_orbital: bool,
    clips: &CellClips<'_>,
    captions: Option<&CaptionSizes>,
) -> Option<u64> {
    hit_object_with_cycles(
        doc,
        (p, r),
        foreground_orbital,
        clips,
        HitGeometry {
            captions,
            spectra: Some(&[]),
            models: None,
        },
        |g| reshiki::cycles::hit(doc, g, p, r),
    )
    .and_then(|hit| match hit {
        ObjectHit::Ink(id) | ObjectHit::Spectrum { curve: id, .. } => Some(id),
        // Object-only callers must not pick a graphic behind a bond.
        ObjectHit::Bond(..) => None,
    })
}

#[derive(Default)]
struct HitGeometry<'a> {
    captions: Option<&'a CaptionSizes>,
    spectra: Option<&'a [SpectrumFrame]>,
    models: Option<&'a ModelFrames>,
}

fn hit_object_with_cycles(
    doc: &Document,
    (p, r): (World, f32),
    foreground_orbital: bool,
    clips: &CellClips<'_>,
    HitGeometry {
        captions,
        spectra,
        models,
    }: HitGeometry<'_>,
    mut cycle_hit: impl FnMut(&reshiki::graphics::Graphic) -> bool,
) -> Option<ObjectHit> {
    let frames;
    let spectra = match spectra {
        Some(cached) => cached,
        None => {
            frames = spectrum_frames(doc);
            &frames
        }
    };
    let spectrum = spectrum_at(spectra, p, clips);
    let mark = || {
        doc.atoms
            .iter()
            .rev()
            .find(|a| {
                !a.marks.is_empty()
                    && doc.atom_drawn(a.id)
                    && reshiki::scientific::document_mark_parts(a, doc)
                        .iter()
                        .any(|part| {
                            reshiki::graphics::flattened(&part.commands)
                                .iter()
                                .any(|points| {
                                    points.windows(2).any(
                                        |q| matches!(q, [a, b] if distance_to_segment(p, *a, *b) < r),
                                    )
                                })
                                && clips.part_hit(a.id, part, p, r)
                        })
                    && clips.allows(a.id, p)
            })
            .map(|a| a.id)
    };
    // Only precompute label ownership when a foreground orbital may need to
    // pass through it. Ordinary foreground graphics retain their fast path.
    let label = || reshiki::scene::atom_label_hit_where(doc, p, 0., |id| clips.allows(id, p));
    let orbital_label = foreground_orbital.then(label);
    // A label an orbital reaches, with its attached marks, is painted right
    // above the topmost front orbital reaching it; graphics stacked at or
    // below that point lie under the visible label or mark, which must reach
    // the atom that owns it. A label and another atom's mark may overlap, so
    // the higher of the two counts.
    let raised: Vec<_> = foreground_orbital
        .then(|| [orbital_label.flatten(), mark()])
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    let label_rank = (!raised.is_empty())
        .then(|| reshiki::scientific::orbital_label_halos(doc).atoms)
        .into_iter()
        .flatten()
        .filter(|(id, _)| raised.contains(id))
        .filter_map(|(_, above)| above)
        .filter_map(|orbital| {
            doc.graphics
                .iter()
                .enumerate()
                .find(|(_, g)| g.id == orbital && clips.allows(g.id, p))
                .map(|(i, g)| (g.layer, i))
        })
        .max();
    let mut graphic = |front| {
        doc.graphics
            .iter()
            .enumerate()
            .filter(|(i, g)| {
                (g.layer >= 0) == front
                    && spectrum.is_none_or(|plot| (g.layer, *i) >= plot.order)
                    && !(orbital_label.flatten().is_some()
                        && matches!(g.kind, reshiki::graphics::GraphicKind::Orbital(_)))
                    && !label_rank.is_some_and(|rank| (g.layer, *i) <= rank)
                    && (if g.cycle.is_some() {
                        cycle_hit(g) && clips.graphic_hit(doc, g, p, r)
                    } else {
                        (if g.table.is_some() { table::border_hit(g, p, r) } else { g.hit_with_text_style(p, r, &doc.drawing_style.text_style()) })
                            && clips.graphic_hit(doc, g, p, r)
                            // A piece wins only where it shows above its assembly.
                            && (g.piece.is_none()
                                || reshiki::equipment::placed::on_top(doc, g.id, p, r))
                            // Text a shape holds is drawn right after it.
                            || g.text.is_some_and(|text| {
                                doc.annotations.iter().any(|a| {
                                    a.id == text
                                        && clips.held_annotation_contains(a, p)
                                })
                            })
                    })
                    && clips.allows(g.id, p)
            })
            .max_by_key(|(i, g)| (g.layer, *i))
            .map(|(_, g)| g.id)
    };
    graphic(true)
        .or_else(mark)
        // A visible atom label owns its H/isotope/charge appendages when
        // selecting, just as it does for hover shortcuts. Keep the exact label
        // bounds so adjacent bonds remain targetable; growth still uses nearest.
        .or_else(|| orbital_label.unwrap_or_else(label))
        .or_else(|| nearest_atom_in_cells(doc, p, r, clips))
        .or_else(|| {
            doc.annotations
                .iter()
                .enumerate()
                .rev()
                .find(|(i, a)| {
                    clips.annotation_contains_with_size(
                        a,
                        p,
                        captions
                            .and_then(|sizes| sizes.get(*i))
                            .map(|size| *size.get_or_init(|| a.size())),
                    )
                })
                .map(|(_, a)| a.id)
        })
        .or_else(|| {
            doc.arrows
                .iter()
                .rev()
                .find(|a| {
                    a.hit(p, r)
                        && clips.allows(a.id, p)
                        && a.paths()
                            .iter()
                            .any(|part| clips.arrow_hit(a.id, part, p, r))
                })
                .map(|a| a.id)
        })
        .map(ObjectHit::Ink)
        .or_else(|| {
            let bond = doc
                .bonds
                .get(nearest_bond_in_cells(doc, p, r * 0.7, clips)?)?;
            Some(ObjectHit::Bond(bond.a, bond.b))
        })
        .or_else(|| graphic(false).map(ObjectHit::Ink))
        .or_else(|| {
            // Transparent plot interiors and empty table cells are lower
            // priority than actual ink, including bonds and model frames.
            let table = doc
                .graphics
                .iter()
                .enumerate()
                .filter(|(_, g)| {
                    reshiki::graphics::table::cell_frames(g).any(|frame| frame.contains(p))
                })
                .max_by_key(|(i, g)| (g.layer, *i));
            let surface = match (spectrum, table) {
                (Some(plot), table) if table.is_none_or(|(i, g)| plot.order > (g.layer, i)) => {
                    ObjectHit::Spectrum {
                        curve: plot.curve,
                        group: plot.group,
                    }
                }
                (_, Some((_, table))) => ObjectHit::Ink(table.id),
                _ => return None,
            };
            if model_frame_hit(doc, p, clips, models).is_some() {
                return None;
            }
            Some(surface)
        })
}

pub(crate) fn nearest_atom(doc: &Document, p: World, r: f32) -> Option<u64> {
    nearest_atom_in_cells(doc, p, r, &CellClips::new(doc))
}

pub(crate) fn atom_label_at(doc: &Document, p: World, r: f32) -> Option<u64> {
    let clips = CellClips::new(doc);
    reshiki::scene::atom_label_hit_where(doc, p, r, |id| clips.allows(id, p))
}

pub(crate) fn nearest_bond(doc: &Document, p: World, r: f32) -> Option<usize> {
    nearest_bond_in_cells(doc, p, r, &CellClips::new(doc))
}

pub(super) fn cell_filter(doc: &Document, p: World) -> impl Fn(u64) -> bool + '_ {
    let clips = CellClips::new(doc);
    move |id| clips.allows(id, p)
}

pub(super) fn ring_at(doc: &Document, p: World) -> Option<Vec<u64>> {
    let clips = CellClips::new(doc);
    reshiki::editing::ring_at_where(doc, p, |id| clips.allows(id, p))
}

fn nearest_atom_in_cells(doc: &Document, p: World, r: f32, clips: &CellClips<'_>) -> Option<u64> {
    if clips.is_empty() {
        return doc.nearest(p, r);
    }
    doc.atoms
        .iter()
        .filter(|a| {
            a.position.distance(p) < r
                && doc.atom_drawn(a.id)
                && clips.allows(a.id, p)
                && clips.point_visible(a.id, a.position)
        })
        .min_by(|a, b| a.position.distance(p).total_cmp(&b.position.distance(p)))
        .map(|a| a.id)
        .or_else(|| {
            reshiki::abbreviations::label_hit_in(doc, p, r, |id, lo, hi| {
                clips.box_hit(id, lo, hi, p, r)
            })
        })
}

fn nearest_bond_in_cells(doc: &Document, p: World, r: f32, clips: &CellClips<'_>) -> Option<usize> {
    if clips.is_empty() {
        reshiki::editing::nearest_bond(doc, p, r)
    } else {
        reshiki::editing::nearest_bond_where(doc, p, r, |a, b, start, end| {
            clips.allows(a, p)
                && clips.allows(b, p)
                && clips.line_hit(
                    a,
                    start,
                    end,
                    doc.drawing_style.world(doc.drawing_style.line_width_pt) * 0.5,
                    p,
                    r,
                )
        })
    }
}

pub(super) fn indicator_allowed(
    owner: reshiki::atom_labels::Owner,
    allowed: impl Fn(u64) -> bool,
) -> bool {
    use reshiki::atom_labels::Owner;
    match owner {
        Owner::Number(id) | Owner::Mapping(id) | Owner::AtomStereo(id) | Owner::StereoGroup(id) => {
            allowed(id)
        }
        Owner::BondStereo(a, b) => allowed(a) && allowed(b),
    }
}

/// Hit rectangles in paint order, with each orbital panel owned by its
/// parent model. Keep gaps between panels out of the hit area.
pub(super) struct ModelFrames {
    ordered: Vec<(usize, World, World)>,
    main: Vec<Option<(World, World)>>,
    links: Vec<std::cell::OnceCell<Vec<u64>>>,
}

impl ModelFrames {
    pub(super) fn new(doc: &Document) -> Self {
        use reshiki::models3d::{Display, frame_lookup, panels};
        let mut bounds_for = frame_lookup(doc);
        let mut frames = Vec::new();
        let mut main = Vec::with_capacity(doc.models.len());
        for (index, model) in doc.models.iter().enumerate() {
            if model.display == Display::TwoD {
                main.push(None);
                continue;
            }
            let bounds = bounds_for(model);
            main.push(bounds);
            if let Some((lo, hi)) = bounds {
                frames.push((index, lo, hi));
            }
            for (panel, _) in panels(doc, model) {
                if let Some((lo, hi)) = bounds_for(&panel) {
                    frames.push((index, lo, hi));
                }
            }
        }
        Self {
            ordered: frames,
            main,
            links: vec![Default::default(); doc.models.len()],
        }
    }

    pub(super) fn main(&self, index: usize) -> Option<(World, World)> {
        self.main.get(index).copied().flatten()
    }

    fn linked_ids(&self, doc: &Document, index: usize) -> Option<&[u64]> {
        let model = doc.models.get(index)?;
        Some(self.links.get(index)?.get_or_init(|| model.linked_ids(doc)))
    }

    pub(super) fn near(&self, p: World, pad: f32) -> bool {
        self.ordered.iter().any(|&(_, lo, hi)| {
            (lo.x - pad..=hi.x + pad).contains(&p.x) && (lo.y - pad..=hi.y + pad).contains(&p.y)
        })
    }

    pub(super) fn at(&self, p: World) -> Option<usize> {
        self.ordered.iter().rev().find_map(|&(i, lo, hi)| {
            ((lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y)).then_some(i)
        })
    }
}

fn model_frame_hit(
    doc: &Document,
    p: World,
    clips: &CellClips<'_>,
    frames: Option<&ModelFrames>,
) -> Option<Vec<u64>> {
    if clips.is_empty() {
        if let Some(frames) = frames {
            return Some(frames.linked_ids(doc, frames.at(p)?)?.to_vec());
        }
        return reshiki::models3d::frame_hit(doc, p);
    }
    let mut bounds_for = reshiki::models3d::frame_lookup(doc);
    doc.models
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, model)| {
            if model.display == reshiki::models3d::Display::TwoD
                || !frames
                    .map_or_else(|| bounds_for(model), |frames| frames.main(index))
                    .is_some_and(|(lo, hi)| {
                        (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y)
                    })
            {
                return None;
            }
            let ids = match frames {
                Some(frames) => frames.linked_ids(doc, index)?.to_vec(),
                None => model.linked_ids(doc),
            };
            ids.iter().all(|id| clips.allows(*id, p)).then_some(ids)
        })
}
pub fn distance_to_segment(p: World, a: World, b: World) -> f32 {
    let v = Vector::new(b.x - a.x, b.y - a.y);
    let len = v.x * v.x + v.y * v.y;
    if len < 0.001 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * v.x + (p.y - a.y) * v.y) / len).clamp(0.0, 1.0);
    p.distance(a.offset(v.x * t, v.y * t))
}
