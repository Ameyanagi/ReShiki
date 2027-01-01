//! Render independent preview ink over the cached rest of the drawing.
//!
//! A ring, template or bond preview, or a partial move, changes a few atoms of
//! a large drawing. A free equipment preview adds one piece. The changed part
//! is drawn from the preview; the rest keeps its scene and tessellation.
//! A rigid figure or molecule drag retains both parts in their original coordinates.
//! The split applies only while the two
//! parts stay apart: no ink, atom, bond or automatic indicator's reach of one
//! comes near the other's. Then no crossing gap, halo,
//! paint order or automatic label placement can differ from drawing the whole
//! preview.
use crate::canvas::{Camera, Rectangle, SelectionBox, World, cache::SceneCache, markers::Markers};
use reshiki::document::Document;
use reshiki::graphics::{Graphic, GraphicStyle, PathCommand};
use reshiki::scene::{self, FigureTarget, Primitive};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

mod cell;
mod edit;
mod plots;
pub(in crate::canvas) use cell::CellPlan;
pub(in crate::canvas) use edit::{ContactPlan, EditPlan};

#[cfg(test)]
mod tests;

type Bounds = (World, World);

/// A broad phase for retained ink. Sorting these boxes never changes the scene's
/// paint order; leaves still use the same inclusive rectangle comparisons.
struct BoundsTree {
    bounds: Bounds,
    contents: BoundsContents,
}

enum BoundsContents {
    Leaf(Range<usize>),
    Branch(Box<[BoundsTree; 2]>),
}

impl BoundsTree {
    fn new(boxes: &mut [Bounds], start: usize) -> Self {
        let bounds = enclosing(boxes).unwrap_or_default();
        let contents = if boxes.len() <= 8 {
            BoundsContents::Leaf(start..start + boxes.len())
        } else {
            let x = bounds.1.x - bounds.0.x >= bounds.1.y - bounds.0.y;
            let coordinate = |b: &Bounds| if x { b.0.x } else { b.0.y };
            let middle = boxes.len() / 2;
            boxes.select_nth_unstable_by(middle, |a, b| coordinate(a).total_cmp(&coordinate(b)));
            let (left, right) = boxes.split_at_mut(middle);
            BoundsContents::Branch(Box::new([
                Self::new(left, start),
                Self::new(right, start + middle),
            ]))
        };
        Self { bounds, contents }
    }

    fn overlaps(&self, boxes: &[Bounds], fragment: &Bounds, all: &Bounds) -> bool {
        overlap(&self.bounds, fragment)
            && match &self.contents {
                BoundsContents::Leaf(range) => boxes
                    .split_at(range.start)
                    .1
                    .iter()
                    .take(range.len())
                    .any(|rest| overlap(rest, all) && overlap(rest, fragment)),
                BoundsContents::Branch(children) => children
                    .iter()
                    .any(|child| child.overlaps(boxes, fragment, all)),
            }
    }
}

#[cfg(test)]
thread_local! {
    static EDIT_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in crate::canvas) static LAYOUT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The audit can measure dependent edits against the other drag caches alone.
    pub(in crate::canvas) static EDIT_CACHE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Tests turn the split off to render the whole-preview reference.
    pub(in crate::canvas) static SPLIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// A retained part of a drawing and the area it can affect.
pub(in crate::canvas) struct ScenePart {
    pub scene: Rc<[Primitive]>,
    pub(super) geometry: std::cell::RefCell<super::SceneGeometryCache>,
    /// Empty: the preview draws its own selection markers below both parts.
    pub markers: Rc<Markers>,
    layout: Vec<Bounds>,
    index: Option<BoundsTree>,
}

/// Keep ink that originally followed a model in its own paint band.
#[derive(Clone)]
pub(in crate::canvas) struct Remainder {
    before: Rc<ScenePart>,
    after: Option<Rc<ScenePart>>,
}

impl ScenePart {
    pub fn new(doc: &Document) -> Self {
        let scene: Rc<[Primitive]> = scene::primitives(doc).into();
        Self::from_scene(doc, scene)
    }

    fn from_scene(doc: &Document, scene: Rc<[Primitive]>) -> Self {
        Self {
            geometry: Default::default(),
            layout: layout(doc, &scene),
            index: None,
            markers: Rc::default(),
            scene,
        }
    }

    fn from_ink(scene: Rc<[Primitive]>) -> Self {
        let mut layout = Vec::new();
        for p in scene.iter() {
            push_ink(p, &mut layout);
        }
        Self {
            geometry: Default::default(),
            layout,
            index: None,
            markers: Rc::default(),
            scene,
        }
        .indexed()
    }

    fn band(ink: &[Primitive]) -> Rc<Self> {
        Rc::new(Self {
            scene: ink.into(),
            geometry: Default::default(),
            markers: Rc::default(),
            layout: Vec::new(),
            index: None,
        })
    }

    fn apart(&self, fragment: &[Bounds]) -> bool {
        enclosing(fragment).is_none_or(|all| match &self.index {
            Some(index) => fragment
                .iter()
                .all(|f| !index.overlaps(&self.layout, f, &all)),
            None => self
                .layout
                .iter()
                .filter(|rest| overlap(rest, &all))
                .all(|rest| !fragment.iter().any(|f| overlap(rest, f))),
        })
    }

    /// `doc` without the sorted `excluded` objects, or `None` when an object
    /// that stays references one of them. `scene` gives `doc`'s own scene,
    /// used for an empty exclusion or to locate a model's paint layer.
    pub fn remainder(
        doc: &Document,
        excluded: &[u64],
        split_model: bool,
        scene: impl FnOnce() -> Rc<[Primitive]>,
    ) -> Option<Remainder> {
        let (part, scene, after) = if excluded.is_empty() {
            (Cow::Borrowed(doc), scene(), None)
        } else {
            let removed = |id: u64| excluded.binary_search(&id).is_ok();
            // Extraction keeps a model only if it has all its links. A cut
            // through those links would silently lose its paint on both sides.
            for model in &doc.models {
                let linked = model.linked_ids(doc);
                let (&first, others) = linked.split_first()?;
                if others.iter().any(|&id| removed(id) != removed(first)) {
                    return None;
                }
            }
            if doc.graphics.iter().filter(|g| !removed(g.id)).any(|g| {
                plot_source_moves(doc, g, removed)
                    || g.table.as_ref().is_some_and(|table| {
                        table
                            .cells
                            .iter()
                            .any(|cell| cell.members.iter().copied().any(removed))
                    })
            }) {
                return None;
            }
            let kept: Vec<_> = doc.object_ids().filter(|&id| !removed(id)).collect();
            let part = reshiki::editing::preserved_expansion_selection(doc, &kept).ok()?;
            if part.object_ids().any(removed) {
                return None;
            }
            let rest = scene::primitives(&part);
            let (before, after) = if split_model {
                let original = reshiki::editing::drag_selection(doc, excluded)?;
                let moving = scene::drag_component(doc, &original)?;
                split_layer_bands(rest, &moving, scene)?
            } else {
                (rest, None)
            };
            (Cow::Owned(part), before.into(), after)
        };
        Some(Remainder {
            before: Rc::new(Self::from_scene(&part, scene).indexed()),
            after: after.map(|ink| Rc::new(Self::from_ink(ink.into()).indexed())),
        })
    }

    fn indexed(mut self) -> Self {
        // Only retained ink needs an index. Tiny drawings are faster without
        // one; larger drawings reuse it across the frames of a drag.
        if self.layout.len() > 64 {
            self.index = Some(BoundsTree::new(&mut self.layout, 0));
        }
        self
    }
}

/// Generic extraction can strip a stationary plot's source. This applies only to
/// moving other objects: a figure drag paints both bands from the original document.
fn plot_source_moves(
    doc: &Document,
    graphic: &Graphic,
    moving: impl Fn(u64) -> bool + Copy,
) -> bool {
    if let Some(mo) = &graphic.mo {
        return mo.molecule.is_some_and(moving);
    }
    let Some(profile) = graphic.energy_profile.as_deref().filter(|p| p.linked) else {
        return false;
    };
    if !profile.cycle_steps.is_empty() {
        return profile.source.is_some_and(|id| {
            moving(id)
                || doc
                    .graphics
                    .iter()
                    .find(|graphic| graphic.id == id)
                    .and_then(|graphic| graphic.cycle.as_deref())
                    .is_some_and(|cycle| {
                        cycle
                            .parts()
                            .any(|(_, part)| part.iter().copied().any(moving))
                    })
        });
    }
    // A stationary profile paints its saved state pictures. Only a known,
    // moving source can connect it to this molecular fragment.
    let step_moves = |arrow: Option<u64>| {
        let step = arrow.and_then(|id| reshiki::reactions::preview(doc, id).ok());
        step.is_some_and(|reaction| reaction.ids().into_iter().any(moving))
    };
    step_moves(profile.source)
        || profile
            .steps
            .iter()
            .skip(1)
            .any(|step| step_moves(step.source))
}

/// Test the whole extent first. For a nearby drawing, check only the
/// individual boxes so empty space between pieces remains available.
struct Footprint {
    boxes: Vec<Bounds>,
    extent: Bounds,
}

impl Footprint {
    fn new(boxes: Vec<Bounds>) -> Option<Self> {
        Some(Self {
            extent: enclosing(&boxes)?,
            boxes,
        })
    }

    fn clear_of(&self, rest: &ScenePart, delta: World, margin: f32) -> bool {
        let padded = |(lo, hi): Bounds| {
            (
                lo.offset(delta.x - margin, delta.y - margin),
                hi.offset(delta.x + margin, delta.y + margin),
            )
        };
        rest.apart(&[padded(self.extent)]) || self.boxes.iter().all(|&b| rest.apart(&[padded(b)]))
    }
}

/// Both paint bands and the selection at the beginning of one rigid figure drag.
pub(in crate::canvas) struct FigurePlan {
    remainder: Rc<ScenePart>,
    after: Option<Rc<ScenePart>>,
    moving: Rc<[Primitive]>,
    pub(super) markers: Rc<Markers>,
    pub selection: Option<SelectionBox>,
    footprint: Footprint,
    origin_clear: std::cell::Cell<Option<(f32, bool)>>,
    translation_checked: std::cell::OnceCell<bool>,
    /// Captions the active preview can lay out after translating the selection.
    /// Each index records whether its original position should move with the band.
    followed_captions: Vec<(usize, bool)>,
    label_margin: f32,
}

impl FigurePlan {
    pub fn new(
        base: &Document,
        target: &FigureTarget<'_>,
        camera: Camera,
        bounds: Rectangle,
        cache: &mut SceneCache,
    ) -> Option<Self> {
        // These scopes can clip or derive ink across object boundaries.
        if !can_split_artwork(base) {
            return None;
        }
        let (remainder, after, moving, footprint, selection, markers) = match target {
            FigureTarget::Artwork(ids) => {
                let part = independent_artwork(base, ids)?;
                let (rest, after, moving, mut footprint) = if part.atoms.is_empty() {
                    // A table's wrapped cell ink and clip are emitted at the
                    // table's paint site, in their original document context.
                    let (rest, moving) = target.layers(base, &cache.plots)?;
                    let (before, after) =
                        split_layer_bands(rest, &moving, || cache.plots.scene(base))?;
                    let mut footprint = Vec::new();
                    for primitive in &moving {
                        push_ink(primitive, &mut footprint);
                    }
                    (
                        ScenePart::from_scene(base, before.into()),
                        after.map(|ink| Rc::new(ScenePart::from_ink(ink.into()))),
                        moving,
                        footprint,
                    )
                } else {
                    // Bonds of different molecules can share a single path.
                    // Build the two complete components in source coordinates.
                    let selected: HashSet<_> = ids.iter().copied().collect();
                    let kept: Vec<_> = base
                        .object_ids()
                        .filter(|id| !selected.contains(id))
                        .collect();
                    let rest = reshiki::editing::drag_selection(base, &kept)?;
                    let moving = scene::drag_component(base, &part)?;
                    let stationary = scene::drag_component(base, &rest)?;
                    let (stationary, after) = if part.models.is_empty() {
                        if moving.iter().any(splits_layer)
                            && stationary_overlaps_removed_split(
                                base, &selected, false, None, camera,
                            )
                        {
                            return None;
                        }
                        (stationary, None)
                    } else {
                        // Orbital meshes can come from outside the drawing. Keep
                        // their existing rigid-fragment and overlap checks unless
                        // the surface travels with a self-contained volume.
                        if part.models.iter().any(|model| model.volume.is_none())
                            && moving
                                .iter()
                                .any(|p| matches!(p, Primitive::Surface { .. }))
                        {
                            return None;
                        }
                        // Verify the extracted model against the original paint order.
                        // Keep ink on opposite sides of its raster layer separate.
                        split_layer_bands(stationary, &moving, || cache.plots.scene(base))?
                    };
                    let footprint = layout(&part, &moving);
                    (
                        ScenePart::from_scene(&rest, stationary.into()),
                        after.map(|ink| Rc::new(ScenePart::from_ink(ink.into()))),
                        moving,
                        footprint,
                    )
                };
                // Include empty interiors and caption boxes. Keep the gaps between
                // separately selected objects free of artificial collision bounds.
                let style = base.drawing_style.text_style();
                footprint.extend(
                    part.graphics
                        .iter()
                        .map(|g| g.bounds_with_text_style(&style)),
                );
                footprint.extend(part.annotations.iter().map(|a| a.bounds()));
                (
                    rest.indexed(),
                    after,
                    moving,
                    footprint,
                    cache.selection(base, ids, camera, bounds),
                    cache.markers(base, ids),
                )
            }
            FigureTarget::ModelView(id) => {
                if base
                    .graphics
                    .iter()
                    .any(|g| g.leader.is_some() || g.cycle.is_some())
                {
                    return None;
                }
                let model = reshiki::models3d::model_of(base, *id)?;
                let (rest, moving) = target.layers(base, &cache.plots)?;
                let (before, after) = if !base.arrows.is_empty()
                    || !base.annotations.is_empty()
                    || base.graphics.iter().any(|g| g.layer >= 0)
                    || base.models.len() > 1
                {
                    split_layer_bands(rest, &moving, || cache.plots.scene(base))?
                } else {
                    (rest, None)
                };
                let footprint = vec![
                    scene::bounds(&moving),
                    reshiki::models3d::frame_with_panels(base, model)?,
                ];
                (
                    ScenePart::from_scene(base, before.into()).indexed(),
                    after.map(|ink| Rc::new(ScenePart::from_ink(ink.into()))),
                    moving,
                    footprint,
                    Some(SelectionBox::model_view(base, *id, camera, bounds)?),
                    Rc::default(),
                )
            }
        };
        let footprint = Footprint::new(footprint)?;
        Some(Self {
            remainder: Rc::new(remainder),
            after,
            moving: moving.into(),
            markers,
            selection,
            footprint,
            origin_clear: Default::default(),
            translation_checked: Default::default(),
            followed_captions: followed_captions(base, target),
            label_margin: 0.12 * label_font(base),
        })
    }

    pub(super) fn at(
        self: &Rc<Self>,
        target: &FigureTarget<'_>,
        base: &Document,
        preview: &Document,
        camera: Camera,
        delta: World,
    ) -> Option<Fragment> {
        // Snap/drop candidates are excluded at the call site. A moved caption
        // can also enter an arrow's attachment slot without touching its ink.
        if preview.arrow_labels != base.arrow_labels
            || self.followed_captions.iter().any(|&(index, moves)| {
                base.annotations
                    .get(index)
                    .zip(preview.annotations.get(index))
                    .is_none_or(|(before, after)| {
                        let expected = if moves {
                            before.position.offset(delta.x, delta.y)
                        } else {
                            before.position
                        };
                        before.id != after.id
                            || expected != after.position
                            || before.format != after.format
                    })
            })
            || !self
                .translation_checked
                .get_or_init(|| pure_translation(target, base, preview, delta))
        {
            return None;
        }
        self.translated(camera, delta)
    }

    /// The candidate is already known to translate the selection exactly.
    /// Paint-order and label clearance still depend on this pointer position.
    pub(super) fn translated(self: &Rc<Self>, camera: Camera, delta: World) -> Option<Fragment> {
        // Include selected atom halos as well as antialiasing in the clearance.
        let margin = if self.markers.has_atom_markers() {
            10.
        } else {
            3.
        } / camera.zoom
            + self.label_margin;
        let apart = |d| {
            self.footprint.clear_of(&self.remainder, d, margin)
                && self
                    .after
                    .as_ref()
                    .is_none_or(|after| self.footprint.clear_of(after, d, margin))
        };
        // Drawing disjoint bands commutes. At either contact, return to the
        // original ordered painter, including all crossing and knockout passes.
        let origin_clear = match self.origin_clear.get() {
            Some((zoom, clear)) if zoom == camera.zoom => clear,
            _ => {
                let clear = apart(World::default());
                self.origin_clear.set(Some((camera.zoom, clear)));
                clear
            }
        };
        (origin_clear && apart(delta)).then(|| Fragment {
            remainder: self.remainder.clone(),
            scene: self.moving.clone(),
            shift: Some(delta),
            peers: None,
            after: self.after.clone(),
            figure: Some(self.clone()),
        })
    }
}

fn can_split_artwork(doc: &Document) -> bool {
    doc.page_layout.is_none()
        && doc.depth_appearance.is_empty()
        && doc.generic.is_empty()
        && !doc
            .models
            .iter()
            .any(|m| m.cell.is_some() || m.turning || m.morph.is_some())
}

fn followed_captions(doc: &Document, target: &FigureTarget<'_>) -> Vec<(usize, bool)> {
    // Numbered drawings run the linked-caption layout on every move. Moving
    // a 3D frame can also reposition its name, independently of the 2D atoms.
    if doc.compound_numbers.is_empty() && !matches!(target, FigureTarget::ModelView(_)) {
        return vec![];
    }
    let followed: HashSet<_> = doc
        .compound_numbers
        .iter()
        .map(|n| n.annotation)
        .chain(doc.property_captions.iter().filter_map(|n| n.annotation))
        .chain(doc.molecule_names.iter().map(|n| n.annotation))
        .collect();
    doc.annotations
        .iter()
        .enumerate()
        .filter(|(_, a)| followed.contains(&a.id))
        .map(|(index, a)| {
            (
                index,
                matches!(target, FigureTarget::Artwork(ids) if ids.contains(&a.id)),
            )
        })
        .collect()
}

/// Check the first eligible draft once for this source/selection, including
/// legacy drawings whose attachments reconcile on the first edit.
fn pure_translation(
    target: &FigureTarget<'_>,
    base: &Document,
    preview: &Document,
    delta: World,
) -> bool {
    let mut expected = base.clone();
    match target {
        FigureTarget::Artwork(ids) => {
            for atom in expected.atoms.iter_mut().filter(|a| ids.contains(&a.id)) {
                atom.position = atom.position.offset(delta.x, delta.y);
            }
            for a in expected.arrows.iter_mut().filter(|a| ids.contains(&a.id)) {
                a.map_points(|p| p.offset(delta.x, delta.y));
            }
            for g in expected.graphics.iter_mut().filter(|g| ids.contains(&g.id)) {
                g.origin = g.origin.offset(delta.x, delta.y);
            }
            for a in expected
                .annotations
                .iter_mut()
                .filter(|a| ids.contains(&a.id))
            {
                a.position = a.position.offset(delta.x, delta.y);
            }
        }
        FigureTarget::ModelView(id) => reshiki::models3d::translate(&mut expected, &[*id], delta),
    }
    expected == *preview
}

fn independent_artwork(doc: &Document, ids: &[u64]) -> Option<Document> {
    independent_part(doc, ids, PartUse::RigidDrag)
}

enum PartUse {
    RigidDrag,
    Edit,
    PlotSource,
}

fn independent_part(doc: &Document, ids: &[u64], usage: PartUse) -> Option<Document> {
    let part = reshiki::editing::drag_selection(doc, ids)?;
    let members: HashSet<_> = ids.iter().copied().collect();
    let selected = |id| members.contains(&id);
    let source_can_move = !part.atoms.is_empty() || !part.arrows.is_empty();
    // A frame follows a rigid drag only when every linked atom moves.
    // Resting-state badges have their own placement outside the retained ink.
    if ids.is_empty()
        || part.graphics.iter().any(|g| g.cycle.is_some())
        || (doc.graphics.iter().any(|g| g.cycle.is_some())
            && reshiki::cycles::part_ids(doc)
                .iter()
                .any(|id| selected(*id)))
        || doc.models.iter().any(|model| {
            let atoms = model.linked_ids(doc);
            if !atoms.iter().copied().any(selected) {
                return false;
            }
            if !atoms.iter().copied().all(selected) {
                return true;
            }
            match usage {
                PartUse::RigidDrag => model.display != reshiki::models3d::Display::Both,
                PartUse::Edit => true,
                PartUse::PlotSource => {
                    model.display != reshiki::models3d::Display::TwoD
                        && (model.surface.is_some()
                            || model.volume.is_some()
                            || !model.panels.is_empty())
                }
            }
        })
        || part.atoms.iter().any(|a| a.resting_state)
        || doc.graphics.iter().any(|g| {
            g.table.as_ref().is_some_and(|t| {
                t.cells
                    .iter()
                    .flat_map(|c| &c.members)
                    .any(|id| selected(*id) != selected(g.id))
            }) || g.leader.as_ref().is_some_and(|l| {
                l.start
                    .iter()
                    .chain(&l.end)
                    .flat_map(|t| t.ids())
                    .any(|id| selected(id) != selected(g.id))
            }) || (!matches!(usage, PartUse::PlotSource)
                && source_can_move
                && plot_source_moves(doc, g, selected))
        })
    {
        return None;
    }
    Some(part)
}

pub(super) struct Fragment {
    pub remainder: Rc<ScenePart>,
    pub peers: Option<Rc<ScenePart>>,
    pub after: Option<Rc<ScenePart>>,
    pub scene: Rc<[Primitive]>,
    pub shift: Option<World>,
    pub figure: Option<Rc<FigurePlan>>,
}

impl Fragment {
    /// Split a small molecular edit or a freely placed piece from the retained
    /// drawing. Return `None` when the parts depend on or meet each other.
    pub fn new(
        cache: &mut SceneCache,
        base: &Document,
        preview: &Document,
        camera: Camera,
        mut move_delta: Option<World>,
    ) -> Option<Self> {
        #[cfg(test)]
        if !SPLIT.with(std::cell::Cell::get) {
            return None;
        }
        if base
            .models
            .iter()
            .any(|m| move_delta.is_none() || m.turning || m.morph.is_some())
        {
            return None;
        }
        let (part, excluded, appended_rank) = if let Some((piece, original)) =
            appended_piece(base, preview)
        {
            if !changed_atoms(base, preview, original)?.is_empty() {
                return None;
            }
            let part = reshiki::editing::preserved_expansion_selection(preview, &[piece]).ok()?;
            let rank = preview.graphics.last().map(|g| {
                (
                    if g.layer < 0 { 0 } else { 4 },
                    g.layer,
                    base.graphics.len(),
                )
            });
            (part, Vec::new(), rank)
        } else {
            let changed = changed_atoms(base, preview, &preview.graphics)?;
            let changed_count = changed.len();
            let atoms = molecules(base, preview, changed);
            if atoms.len() > changed_count {
                // At least one bonded neighbor stayed put. Avoid copying and
                // translating the entire linked model to test for a rigid move.
                move_delta = None;
            }
            // A cycle's arrows follow its parts, so moving one redraws it whole.
            let held = reshiki::cycles::part_ids(base);
            if atoms.iter().any(|id| held.contains(id)) {
                return None;
            }
            let ids: Vec<_> = preview
                .atoms
                .iter()
                .map(|a| a.id)
                .filter(|id| atoms.contains(id))
                .collect();
            let part = reshiki::editing::preserved_expansion_selection(preview, &ids).ok()?;
            let drawn: HashSet<_> = part.object_ids().chain(atoms).collect();
            let mut excluded: Vec<_> = base.object_ids().filter(|id| drawn.contains(id)).collect();
            excluded.sort_unstable();
            (part, excluded, None)
        };
        // A rigid shift can reuse the complete model. When just part of a
        // linked drawing moves, repaint its component at its new bounds.
        let rigid = move_delta
            .filter(|_| {
                part.models
                    .iter()
                    .any(|m| m.display != reshiki::models3d::Display::TwoD)
            })
            .and_then(|delta| rigid_part(base, &part, &excluded, delta));
        // ScenePart::remainder rejects cuts through model links. Keep the
        // ordered fallback for crystals, hidden drawings and surface layers
        // unless their whole frame translates rigidly.
        if rigid.is_none()
            && part.models.iter().any(|model| {
                model.cell.is_some()
                    || model.display == reshiki::models3d::Display::ThreeD
                    || (model.display == reshiki::models3d::Display::Both
                        && (model.surface.is_some()
                            || model.volume.is_some()
                            || !model.panels.is_empty()))
            })
        {
            return None;
        }
        // Only a deforming model is repainted in document coordinates. A
        // shifted orbital can sample different pixels at fractional offsets,
        // so retain the ordered overlap check for rigid moves.
        let split_model = rigid.is_none()
            && part
                .models
                .iter()
                .any(|m| m.display == reshiki::models3d::Display::Both);
        let Remainder {
            before: remainder,
            after,
        } = cache.remainder(base, &excluded, split_model)?;
        let (scene, mut fragment, shift) = if let Some((original, delta)) = rigid {
            let cached = cache.moved_part(base, &excluded, &original);
            (cached.scene.clone(), cached.layout.clone(), Some(delta))
        } else {
            let scene: Rc<[Primitive]> = scene::primitives(&part).into();
            let boxes = layout(&part, &scene);
            (scene, boxes, None)
        };
        if after.is_none() && scene.iter().any(splits_layer) {
            let excluded_set: HashSet<_> = excluded.iter().copied().collect();
            if stationary_overlaps_removed_split(
                base,
                &excluded_set,
                !part.models.is_empty(),
                appended_rank,
                camera,
            ) {
                return None;
            }
        }
        // A pixel of antialiasing and a little more for estimated text widths,
        // plus the gap automatic hydrogens, charges and group labels keep from
        // other ink: 0.12 of their font size.
        let margin = 3. / camera.zoom + 0.12 * label_font(preview);
        let delta = shift.unwrap_or_default();
        for (lo, hi) in &mut fragment {
            *lo = lo.offset(delta.x, delta.y).offset(-margin, -margin);
            *hi = hi.offset(delta.x, delta.y).offset(margin, margin);
        }
        (remainder.apart(&fragment) && after.as_ref().is_none_or(|band| band.apart(&fragment)))
            .then_some(Self {
                remainder,
                scene,
                shift,
                peers: None,
                after,
                figure: None,
            })
    }
}

fn rigid_part(
    base: &Document,
    part: &Document,
    excluded: &[u64],
    delta: World,
) -> Option<(Document, World)> {
    let original = reshiki::editing::preserved_expansion_selection(base, excluded).ok()?;
    let mut moved = original.clone();
    moved.translate(&original.all_ids(), delta.x, delta.y);
    (moved == *part).then_some((original, delta))
}

fn appended_piece<'a>(base: &Document, preview: &'a Document) -> Option<(u64, &'a [Graphic])> {
    // Cells and page clipping depend on the full scene. A solver that seats the
    // new piece also changes ports or paint order, checked below by changed_atoms.
    let (piece, original) = preview.graphics.split_last()?;
    (original.len() == base.graphics.len()
        && piece.piece.is_some()
        && piece.style.effects.opacity == Some(0.5)
        && base.page_layout.is_none()
        && !base.graphics.iter().any(|g| g.table.is_some()))
    .then_some((piece.id, original))
}

/// Atoms whose drawing can differ, or `None` when anything besides atoms,
/// bonds and abbreviations differs after setting aside the free preview piece.
/// Rear opacity depends on the whole drawing. Model records must be
/// unchanged even when the linked 2D coordinates move.
fn changed_atoms(
    base: &Document,
    preview: &Document,
    original_graphics: &[Graphic],
) -> Option<HashSet<u64>> {
    if !same_context(base, preview)
        || base.annotations != preview.annotations
        || base.arrows != preview.arrows
        || base.arrow_labels != preview.arrow_labels
        || base.groups != preview.groups
        || original_graphics != base.graphics
    {
        return None;
    }
    let mut changed: HashSet<_> = differing(&base.atoms, &preview.atoms, |a| a.id)
        .map(|a| a.id)
        .collect();
    changed.extend(differing(&base.bonds, &preview.bonds, |b| (b.a, b.b)).flat_map(|b| [b.a, b.b]));
    changed.extend(
        differing(&base.abbreviations, &preview.abbreviations, |g| g.anchor)
            .flat_map(|g| g.members.iter().copied().chain([g.anchor])),
    );
    Some(changed)
}

/// Inputs outside the editable object collections that both bands must share.
fn same_context(base: &Document, preview: &Document) -> bool {
    let Document {
        generic,
        canvas_theme,
        color_theme,
        custom_theme,
        drawing_style,
        page_layout,
        abbreviations: _,
        atom_labels,
        ring_fills,
        highlight_style,
        depth_appearance,
        version,
        atoms: _,
        bonds: _,
        annotations: _,
        molecule_names,
        property_captions,
        compound_numbers,
        arrows: _,
        arrow_labels: _,
        graphics: _,
        groups: _,
        reactions,
        models,
        recent_colors,
        piece_definitions,
        on_other_canvas: _,
        seats,
        // Calculation data is never drawn.
        science: _,
        calc_level: _,
    } = preview;
    depth_appearance.is_empty()
        && base.depth_appearance.is_empty()
        && *models == base.models
        && *generic == base.generic
        && *canvas_theme == base.canvas_theme
        && *color_theme == base.color_theme
        && *custom_theme == base.custom_theme
        && *drawing_style == base.drawing_style
        && *page_layout == base.page_layout
        && *atom_labels == base.atom_labels
        && *ring_fills == base.ring_fills
        && *highlight_style == base.highlight_style
        && *version == base.version
        && *molecule_names == base.molecule_names
        && *property_captions == base.property_captions
        && *compound_numbers == base.compound_numbers
        && *piece_definitions == base.piece_definitions
        && *seats == base.seats
        && *reactions == base.reactions
        && *recent_colors == base.recent_colors
}

/// Entries of `a` or `b` without an equal entry under the same key in the
/// other. Previews append, insert or edit in one place, so only the run
/// between the equal start and end is matched by key.
fn differing<'a, T: PartialEq, K: Hash + Eq>(
    a: &'a [T],
    b: &'a [T],
    key: impl Fn(&T) -> K,
) -> impl Iterator<Item = &'a T> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (a.split_at(start).1, b.split_at(start).1);
    let end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (a.split_at(a.len() - end).0, b.split_at(b.len() - end).0);
    let before: HashMap<_, _> = a.iter().map(|x| (key(x), x)).collect();
    let kept: HashSet<_> = b
        .iter()
        .filter(|y| before.get(&key(y)) == Some(y))
        .map(&key)
        .collect();
    a.iter().chain(b).filter(move |x| !kept.contains(&key(x)))
}

/// Every atom bonded, in either drawing, to a changed one.
fn molecules(base: &Document, preview: &Document, mut atoms: HashSet<u64>) -> HashSet<u64> {
    let mut neighbors: HashMap<u64, Vec<u64>> = HashMap::new();
    for b in base.bonds.iter().chain(&preview.bonds) {
        neighbors.entry(b.a).or_default().push(b.b);
        neighbors.entry(b.b).or_default().push(b.a);
    }
    let mut stack: Vec<_> = atoms.iter().copied().collect();
    while let Some(id) = stack.pop() {
        for &next in neighbors.get(&id).into_iter().flatten() {
            if atoms.insert(next) {
                stack.push(next);
            }
        }
    }
    atoms
}

/// The largest label font size, in world units.
fn label_font(doc: &Document) -> f32 {
    let styles = doc
        .atoms
        .iter()
        .filter_map(|a| a.text_style.as_ref())
        .chain(
            doc.abbreviations
                .iter()
                .filter_map(|g| g.label_style.as_ref()),
        );
    let pt = styles
        .map(|style| style.size_pt)
        .fold(doc.drawing_style.font_size_pt, f32::max);
    doc.drawing_style.world(pt)
}

/// Where `doc`'s drawing `scene` paints, and what automatic placement in
/// another molecule would avoid even without ink: atoms, bonds (both may be
/// invisible) and where each automatic indicator searches.
fn layout(doc: &Document, scene: &[Primitive]) -> Vec<Bounds> {
    layout_with(doc, scene, push_ink)
}

fn layout_with<'a>(
    doc: &Document,
    scene: impl IntoIterator<Item = &'a Primitive>,
    ink: fn(&Primitive, &mut Vec<Bounds>),
) -> Vec<Bounds> {
    #[cfg(test)]
    LAYOUT_BUILDS.update(|n| n + 1);
    let mut boxes = Vec::new();
    for p in scene {
        ink(p, &mut boxes);
    }
    boxes.extend(
        doc.atoms
            .iter()
            .map(|a| (a.position.offset(-3., -3.), a.position.offset(3., 3.))),
    );
    boxes.extend(doc.bonds.iter().filter_map(|b| {
        let (p, q) = (doc.atom(b.a)?.position, doc.atom(b.b)?.position);
        Some((
            World::new(p.x.min(q.x), p.y.min(q.y)),
            World::new(p.x.max(q.x), p.y.max(q.y)),
        ))
    }));
    // Indicators avoid label line boxes, which reach beyond the ink by less
    // than half the font size.
    let font = label_font(doc) / 2.;
    for indicator in reshiki::atom_labels::indicators(doc) {
        let (c, reach) = (indicator.center, indicator.reach() + font);
        boxes.push((c.offset(-reach, -reach), c.offset(reach, reach)));
    }
    boxes
}

/// Where a primitive can paint. A path holds every bond of one color, so
/// each of its subpaths counts on its own; a halo adds the paper it spreads.
fn push_ink(p: &Primitive, ink: &mut Vec<(World, World)>) {
    match p {
        Primitive::Path {
            commands,
            style,
            filled,
        } => {
            for subpath in commands.chunk_by(|_, c| !matches!(c, PathCommand::Move(_))) {
                ink.push(scene::bounds(&[Primitive::Path {
                    commands: subpath.to_vec(),
                    style: style.clone(),
                    filled: *filled,
                }]));
            }
        }
        Primitive::Opacity { primitive, .. } => push_ink(primitive, ink),
        Primitive::MoLevel { primitives, .. } => {
            for p in primitives {
                push_ink(p, ink);
            }
        }
        Primitive::Halo { radius, primitives } => {
            let (lo, hi) = scene::bounds(primitives);
            ink.push((lo.offset(-radius, -radius), hi.offset(*radius, *radius)));
        }
        p => ink.push(scene::bounds(std::slice::from_ref(p))),
    }
}

fn splits_layer(p: &Primitive) -> bool {
    match p {
        p if crate::canvas::models3d::is_model(p) => true,
        Primitive::Picture(_) => true,
        Primitive::Opacity { primitive, .. } => splits_layer(primitive),
        Primitive::MoLevel { primitives, .. } => primitives.iter().any(splits_layer),
        _ => false,
    }
}

/// Keep stationary bands separated across a removed raster/picture layer split.
/// Merging them into one retained layer changes WGPU MSAA compositing where
/// stationary primitives on opposite sides of the removed split overlap.
fn split_layer_bands<T: AsRef<[Primitive]>>(
    rest: Vec<Primitive>,
    moving: &[Primitive],
    full: impl FnOnce() -> T,
) -> Option<(Vec<Primitive>, Option<Vec<Primitive>>)> {
    if !moving.iter().any(splits_layer) || rest.is_empty() {
        return Some((rest, None));
    }
    let splits = removed_layer_splits(full().as_ref(), &rest, moving)?;
    match splits.as_slice() {
        [] => Some((rest, None)),
        &[split] => {
            let mut before = rest;
            let after = before.split_off(split);
            Some((before, (!after.is_empty()).then_some(after)))
        }
        _ => None,
    }
}

// The bond painter fills separate molecules' outlines in one path per ink.
// Only opaque, plain fills can be separated at closed contour boundaries.
fn bond_outlines(p: &Primitive) -> Option<(&GraphicStyle, &[PathCommand])> {
    let Primitive::Path {
        commands,
        style,
        filled: true,
    } = p
    else {
        return None;
    };
    (style.width_pt == 0.
        && style.fill == Some(style.stroke)
        && style.effects.is_plain()
        && !commands.is_empty())
    .then_some((style, commands))
}

/// Find interior indices in `rest` where a removed layer-splitting primitive
/// sat in `full`. Returns `None` if the interleaving is ambiguous.
fn removed_layer_splits(
    full: &[Primitive],
    rest: &[Primitive],
    moving: &[Primitive],
) -> Option<Vec<usize>> {
    if full.len() > rest.len() + moving.len() {
        return None;
    }
    let prefix = full.iter().zip(rest).take_while(|(a, b)| a == b).count();
    let suffix = full
        .iter()
        .rev()
        .zip(rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if full.len() == rest.len() + moving.len() && prefix + suffix >= rest.len() {
        let lo = rest.len().saturating_sub(suffix);
        let hi = prefix.min(rest.len());
        let start = (lo..=hi).find(|&s| full.get(s..s + moving.len()) == Some(moving))?;
        return Some(if start > 0 && start < rest.len() {
            vec![start]
        } else {
            Vec::new()
        });
    }
    let mut r = 0;
    let mut m = 0;
    let mut splits = Vec::new();
    let mut pending_split = false;
    for p in full {
        match (rest.get(r) == Some(p), moving.get(m) == Some(p)) {
            (false, true) => {
                if splits_layer(p) && r > 0 {
                    pending_split = true;
                }
                m += 1;
                continue;
            }
            (false, false) => {
                // A shared fill consumes one path from each band. Match every
                // contour in order, without guessing ownership or splitting a bond.
                let (style, all) = bond_outlines(p)?;
                let (rest_style, mut stationary) = bond_outlines(rest.get(r)?)?;
                let (move_style, mut dragged) = bond_outlines(moving.get(m)?)?;
                if style != rest_style || style != move_style {
                    return None;
                }
                for outline in all.split_inclusive(|c| *c == PathCommand::Close) {
                    if !matches!(outline, [PathCommand::Move(_), .., PathCommand::Close]) {
                        return None;
                    }
                    match (
                        stationary.strip_prefix(outline),
                        dragged.strip_prefix(outline),
                    ) {
                        (Some(tail), None) => stationary = tail,
                        (None, Some(tail)) => dragged = tail,
                        _ => return None,
                    }
                }
                if !stationary.is_empty() || !dragged.is_empty() {
                    return None;
                }
                m += 1;
            }
            (true, true) => return None,
            (true, false) => {}
        }
        if pending_split {
            if splits.last().copied() != Some(r) {
                splits.push(r);
            }
            pending_split = false;
        }
        r += 1;
    }
    (r == rest.len() && m == moving.len()).then_some(splits)
}

type PaintRank = (u8, i32, usize);

/// Whether any stationary objects on opposite sides of a removed layer-splitting
/// object overlap in world space. Used where `remainder` stays one band.
fn stationary_overlaps_removed_split(
    base: &Document,
    excluded: &HashSet<u64>,
    moving_models: bool,
    extra_split: Option<PaintRank>,
    camera: Camera,
) -> bool {
    let mut removed_splits = Vec::new();
    if let Some(rank) = extra_split {
        removed_splits.push(rank);
    }
    if moving_models {
        for (index, model) in base.models.iter().enumerate() {
            if model.display != reshiki::models3d::Display::TwoD
                && model
                    .linked_ids(base)
                    .iter()
                    .any(|id| excluded.contains(id))
            {
                removed_splits.push((2, 0, index));
            }
        }
    }
    for (index, g) in base.graphics.iter().enumerate() {
        if excluded.contains(&g.id) {
            removed_splits.push((if g.layer < 0 { 0 } else { 4 }, g.layer, index));
        }
    }
    if removed_splits.is_empty() {
        return false;
    }
    let pad = 4. / camera.zoom;
    let padded = |(lo, hi): Bounds| (lo.offset(-pad, -pad), hi.offset(pad, pad));
    let style = base.drawing_style.text_style();
    let mut stationary: Vec<(PaintRank, Bounds)> = Vec::new();
    for (index, g) in base.graphics.iter().enumerate() {
        if !excluded.contains(&g.id) {
            stationary.push((
                (if g.layer < 0 { 0 } else { 4 }, g.layer, index),
                padded(g.bounds_with_text_style(&style)),
            ));
        }
    }
    for atom in &base.atoms {
        if !excluded.contains(&atom.id) {
            stationary.push((
                (1, 0, 0),
                padded((
                    atom.position.offset(-12., -12.),
                    atom.position.offset(12., 12.),
                )),
            ));
        }
    }
    for bond in &base.bonds {
        if !excluded.contains(&bond.a)
            && !excluded.contains(&bond.b)
            && let Some((a, b)) = base.atom(bond.a).zip(base.atom(bond.b))
        {
            let (p, q) = (a.position, b.position);
            stationary.push((
                (1, 0, 0),
                padded((
                    World::new(p.x.min(q.x), p.y.min(q.y)),
                    World::new(p.x.max(q.x), p.y.max(q.y)),
                )),
            ));
        }
    }
    for (index, model) in base.models.iter().enumerate() {
        if model.display != reshiki::models3d::Display::TwoD
            && !model
                .linked_ids(base)
                .iter()
                .any(|id| excluded.contains(id))
            && let Some(bounds) = reshiki::models3d::frame_with_panels(base, model)
        {
            stationary.push(((2, 0, index), padded(bounds)));
        }
    }
    for (index, arrow) in base.arrows.iter().enumerate() {
        if !excluded.contains(&arrow.id) {
            stationary.push(((3, 0, index), padded(arrow.bounds())));
        }
    }
    for (index, annotation) in base.annotations.iter().enumerate() {
        if !excluded.contains(&annotation.id) {
            stationary.push(((3, 1, index), padded(annotation.bounds())));
        }
    }
    removed_splits.iter().any(|&split| {
        let before: Vec<Bounds> = stationary
            .iter()
            .filter(|(rank, _)| *rank < split)
            .map(|(_, b)| *b)
            .collect();
        let after: Vec<Bounds> = stationary
            .iter()
            .filter(|(rank, _)| *rank > split)
            .map(|(_, b)| *b)
            .collect();
        let Some((before_all, after_all)) = enclosing(&before).zip(enclosing(&after)) else {
            return false;
        };
        if !overlap(&before_all, &after_all) {
            return false;
        }
        before
            .iter()
            .filter(|b| overlap(b, &after_all))
            .any(|b| after.iter().any(|a| overlap(b, a)))
    })
}

fn overlap(a: &(World, World), b: &(World, World)) -> bool {
    a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y
}

fn enclosing(boxes: &[Bounds]) -> Option<Bounds> {
    boxes.iter().copied().reduce(|(a, b), (c, d)| {
        (
            World::new(a.x.min(c.x), a.y.min(c.y)),
            World::new(b.x.max(d.x), b.y.max(d.y)),
        )
    })
}
