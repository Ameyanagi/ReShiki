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
use reshiki::graphics::{Graphic, PathCommand};
use reshiki::scene::{self, FigureTarget, Primitive};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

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
    pub(in crate::canvas) static LAYOUT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests turn the split off to render the whole-preview reference.
    pub(in crate::canvas) static SPLIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// A retained part of a drawing and the area it can affect.
pub(in crate::canvas) struct ScenePart {
    pub scene: Rc<[Primitive]>,
    /// Empty: the preview draws its own selection markers below both parts.
    pub markers: Rc<Markers>,
    layout: Vec<Bounds>,
    index: Option<BoundsTree>,
}

impl ScenePart {
    pub fn new(doc: &Document) -> Self {
        let scene: Rc<[Primitive]> = scene::primitives(doc).into();
        Self::from_scene(doc, scene)
    }

    fn from_scene(doc: &Document, scene: Rc<[Primitive]>) -> Self {
        Self {
            layout: layout(doc, &scene),
            index: None,
            markers: Rc::default(),
            scene,
        }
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
    /// used when nothing is excluded.
    pub fn remainder(
        doc: &Document,
        excluded: &[u64],
        scene: impl FnOnce() -> Rc<[Primitive]>,
    ) -> Option<Self> {
        let (part, scene) = if excluded.is_empty() {
            (Cow::Borrowed(doc), scene())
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
            let scene = scene::primitives(&part).into();
            (Cow::Owned(part), scene)
        };
        Some(Self::from_scene(&part, scene).indexed())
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

/// Both paint bands and the selection at the beginning of one rigid figure drag.
pub(in crate::canvas) struct FigurePlan {
    remainder: Rc<ScenePart>,
    moving: Rc<[Primitive]>,
    pub(super) markers: Rc<Markers>,
    pub(super) geometry: std::cell::RefCell<super::SceneGeometryCache>,
    pub selection: Option<SelectionBox>,
    extent: Bounds,
    label_margin: f32,
}

impl FigurePlan {
    pub fn new(
        base: &Document,
        target: &FigureTarget<'_>,
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<Self> {
        // These scopes can clip or derive ink across object boundaries.
        if base.page_layout.is_some()
            || !base.depth_appearance.is_empty()
            || !base.generic.is_empty()
            || base.graphics.iter().any(|g| {
                g.table.is_some() || g.panel.is_some() || g.cycle.is_some() || g.leader.is_some()
            })
            || base
                .models
                .iter()
                .any(|m| m.cell.is_some() || m.turning || m.morph.is_some())
        {
            return None;
        }
        let (remainder, moving, moving_extent) = match target {
            FigureTarget::Artwork(ids)
                if !ids.is_empty() && ids.iter().all(|&id| base.atom(id).is_some()) =>
            {
                // Extraction rejects cuts through bonds and expands dependencies.
                // Only complete, independent 2D components translate here.
                let part = reshiki::editing::preserved_expansion_selection(base, ids).ok()?;
                if !part.models.is_empty()
                    || part.atoms.len() != ids.len()
                    || part.object_ids().count() != ids.len()
                {
                    return None;
                }
                let mut excluded = ids.to_vec();
                excluded.sort_unstable();
                let rest =
                    ScenePart::remainder(base, &excluded, || scene::primitives(base).into())?;
                let moving = scene::primitives(&part);
                // Include the reach of automatic labels, even outside the ink.
                let extent = enclosing(&layout(&part, &moving))?;
                (rest, moving, extent)
            }
            FigureTarget::Artwork(ids) if !free_artwork(base, ids) => return None,
            _ => {
                let (rest, moving) = target.layers(base)?;
                let extent = scene::bounds(&moving);
                (
                    ScenePart::from_scene(base, rest.into()).indexed(),
                    moving,
                    extent,
                )
            }
        };
        let (selection, extent, markers) = match target {
            FigureTarget::Artwork(ids) => (
                SelectionBox::new(base, ids, camera, bounds),
                scene::drawing_selection_bounds(base, ids, None)?,
                Markers::new(base, ids),
            ),
            FigureTarget::ModelView(id) => {
                let model = reshiki::models3d::model_of(base, *id)?;
                (
                    Some(SelectionBox::model_view(base, *id, camera, bounds)?),
                    reshiki::models3d::frame_with_panels(base, model)?,
                    Markers::default(),
                )
            }
        };
        let extent = enclosing(&[extent, moving_extent])?;
        Some(Self {
            remainder: Rc::new(remainder),
            moving: moving.into(),
            markers: Rc::new(markers),
            geometry: Default::default(),
            selection,
            extent,
            label_margin: 0.12 * label_font(base),
        })
    }

    fn at(
        self: &Rc<Self>,
        target: &FigureTarget<'_>,
        base: &Document,
        preview: &Document,
        camera: Camera,
        delta: World,
    ) -> Option<Fragment> {
        let margin = 3. / camera.zoom + self.label_margin;
        let (lo, hi) = self.extent;
        let padded = |d: World| {
            (
                lo.offset(d.x - margin, d.y - margin),
                hi.offset(d.x + margin, d.y + margin),
            )
        };
        if !self
            .remainder
            .apart(&[padded(World::default()), padded(delta)])
        {
            return None;
        }
        // Compare the complete candidate. Snapping, caption layout, or a
        // future edit to the draft may have changed more than these positions.
        let mut expected = base.clone();
        match target {
            FigureTarget::Artwork(ids) => {
                for atom in expected.atoms.iter_mut().filter(|a| ids.contains(&a.id)) {
                    atom.position = atom.position.offset(delta.x, delta.y);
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
            FigureTarget::ModelView(id) => {
                reshiki::models3d::translate(&mut expected, &[*id], delta)
            }
        }
        (expected == *preview).then(|| Fragment {
            remainder: self.remainder.clone(),
            scene: self.moving.clone(),
            shift: Some(delta),
            figure: Some(self.clone()),
        })
    }
}

fn free_artwork(doc: &Document, ids: &[u64]) -> bool {
    use reshiki::graphics::GraphicKind;
    let selected = |id: &u64| ids.contains(id);
    let supported = if let [id] = ids {
        // Both plots place their pictures and connectors in the graphic frame.
        // Profile ink comes from saved geometries, even if the source has changed.
        // FigureTarget::layers paints both plots against the full document.
        doc.graphics
            .iter()
            .find(|g| g.id == *id)
            .is_some_and(|g| g.mo.is_some() || g.energy_profile.is_some())
    } else {
        let mut artwork = doc.graphics.iter().filter(|g| selected(&g.id));
        doc.groups.iter().any(|group| {
            group.layout.is_none()
                && group.members.len() == ids.len()
                && group.members.iter().all(selected)
        }) && artwork
            .clone()
            .any(|g| g.ir.is_some() || g.uv.is_some() || g.orbital_path.is_some())
            && artwork.all(|g| matches!(g.kind, GraphicKind::Line | GraphicKind::Path))
            && !doc.atoms.iter().any(|a| selected(&a.id))
            && !doc.arrows.iter().any(|a| selected(&a.id))
    };
    // The normal component extractor rejects partial groups and reaction
    // scopes and includes any attached arrow, molecule or held annotation.
    supported
        && reshiki::editing::preserved_expansion_selection(doc, ids).is_ok_and(|part| {
            part.object_ids().all(|id| selected(&id)) && part.object_ids().count() == ids.len()
        })
        && !doc.graphics.iter().any(|g| {
            g.text.is_some_and(|id| selected(&id)) || (selected(&g.id) && g.text.is_some())
        })
}

pub(super) struct Fragment {
    pub remainder: Rc<ScenePart>,
    pub scene: Rc<[Primitive]>,
    pub shift: Option<World>,
    pub figure: Option<Rc<FigurePlan>>,
}

impl Fragment {
    pub fn figure(
        cache: &mut SceneCache,
        base: &Document,
        preview: &Document,
        target: FigureTarget<'_>,
        view: (Camera, Rectangle),
        delta: World,
    ) -> Option<Self> {
        let (camera, bounds) = view;
        cache
            .figure_plan(base, &target, camera, bounds)?
            .at(&target, base, preview, camera, delta)
    }

    /// Split a small molecular edit or a freely placed piece from the retained
    /// drawing. Return `None` when the parts depend on or meet each other.
    pub fn new(
        cache: &mut SceneCache,
        base: &Document,
        preview: &Document,
        camera: Camera,
        move_delta: Option<World>,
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
        let (part, excluded) = if let Some((piece, original)) = appended_piece(base, preview) {
            if !changed_atoms(base, preview, original)?.is_empty() {
                return None;
            }
            let part = reshiki::editing::preserved_expansion_selection(preview, &[piece]).ok()?;
            (part, Vec::new())
        } else {
            let atoms = molecules(
                base,
                preview,
                changed_atoms(base, preview, &preview.graphics)?,
            );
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
            (part, excluded)
        };
        // The rigid translation plan was unavailable. A deforming 2D
        // component needs fresh ink; a moving model must translate as a unit.
        let rigid = move_delta
            .filter(|_| {
                part.models
                    .iter()
                    .any(|m| m.display != reshiki::models3d::Display::TwoD)
            })
            .and_then(|delta| rigid_part(base, &part, &excluded, delta));
        if !part.models.is_empty() {
            // Only a model whose own links move needs a proven rigid shift.
            // Wholly stationary model frames stay in the cached remainder.
            rigid.as_ref()?;
        }
        let remainder = cache.remainder(base, &excluded)?;
        let (scene, mut fragment, shift) = if let Some((original, delta)) = rigid {
            let cached = cache.moved_part(base, &excluded, &original);
            (cached.scene.clone(), cached.layout.clone(), Some(delta))
        } else {
            let scene: Rc<[Primitive]> = scene::primitives(&part).into();
            let boxes = layout(&part, &scene);
            (scene, boxes, None)
        };
        // A pixel of antialiasing and a little more for estimated text widths,
        // plus the gap automatic hydrogens, charges and group labels keep from
        // other ink: 0.12 of their font size.
        let margin = 3. / camera.zoom + 0.12 * label_font(preview);
        let delta = shift.unwrap_or_default();
        for (lo, hi) in &mut fragment {
            *lo = lo.offset(delta.x, delta.y).offset(-margin, -margin);
            *hi = hi.offset(delta.x, delta.y).offset(margin, margin);
        }
        remainder.apart(&fragment).then_some(Self {
            remainder,
            scene,
            shift,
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
/// Rear opacity depends on the whole drawing. Models can only be split
/// for a rigid move.
fn changed_atoms(
    base: &Document,
    preview: &Document,
    original_graphics: &[Graphic],
) -> Option<HashSet<u64>> {
    let Document {
        generic,
        canvas_theme,
        color_theme,
        custom_theme,
        drawing_style,
        page_layout,
        abbreviations,
        atom_labels,
        ring_fills,
        highlight_style,
        depth_appearance,
        version,
        atoms,
        bonds,
        annotations,
        molecule_names,
        property_captions,
        compound_numbers,
        arrows,
        arrow_labels,
        graphics: _,
        groups,
        reactions,
        models,
        recent_colors,
        piece_definitions,
        on_other_canvas: _,
        seats,
        // Calculation data is never drawn.
        science: _,
    } = preview;
    let same = depth_appearance.is_empty()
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
        && *annotations == base.annotations
        && *molecule_names == base.molecule_names
        && *property_captions == base.property_captions
        && *compound_numbers == base.compound_numbers
        && *piece_definitions == base.piece_definitions
        && *seats == base.seats
        && *arrows == base.arrows
        && *arrow_labels == base.arrow_labels
        && original_graphics == base.graphics
        && *groups == base.groups
        && *reactions == base.reactions
        && *recent_colors == base.recent_colors;
    if !same {
        return None;
    }
    let mut changed: HashSet<_> = differing(&base.atoms, atoms, |a| a.id)
        .map(|a| a.id)
        .collect();
    changed.extend(differing(&base.bonds, bonds, |b| (b.a, b.b)).flat_map(|b| [b.a, b.b]));
    changed.extend(
        differing(&base.abbreviations, abbreviations, |g| g.anchor)
            .flat_map(|g| g.members.iter().copied().chain([g.anchor])),
    );
    Some(changed)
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
fn layout(doc: &Document, scene: &[Primitive]) -> Vec<(World, World)> {
    #[cfg(test)]
    LAYOUT_BUILDS.update(|n| n + 1);
    let mut boxes = Vec::new();
    for p in scene {
        push_ink(p, &mut boxes);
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
        Primitive::Halo { radius, primitives } => {
            let (lo, hi) = scene::bounds(primitives);
            ink.push((lo.offset(-radius, -radius), hi.offset(*radius, *radius)));
        }
        p => ink.push(scene::bounds(std::slice::from_ref(p))),
    }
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
