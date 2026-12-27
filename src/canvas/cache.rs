//! Canvas-local derived data, invalidated by document contents rather than edit hooks.
//! Keeping one snapshot covers imports, undo/redo, styles and in-place edits alike.
use super::paper::{
    CellPlan, ContactPlan, EditPlan, FigurePlan, Remainder, SceneGeometryCache, ScenePart,
    Translation,
};
use super::{Camera, Document, Rectangle, SelectionBox, nmr};
use reshiki::rear_opacity::Paint;
use reshiki::scene::{self, Primitive};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
pub(super) struct SceneCache {
    document: Option<Document>,
    scene: Option<Rc<[Primitive]>>,
    model_scene: Option<scene::ModelScene>,
    pub(super) plots: scene::PlotLayouts,
    table_ranges: scene::table::PaintRanges,
    profile_scene: Option<ProfileScene>,
    stretch: Option<Rc<reshiki::editing::reference::Stretch>>,
    stretch_key: Option<(u64, u64)>,
    opacity: Option<Rc<Paint>>,
    ids: Vec<u64>,
    /// The key-object ids the cached [`SceneCache::markers`] were built with.
    markers_key: Vec<u64>,
    /// The key-object ids the cached [`SceneCache::object_outlines`] were built with.
    object_outlines_key: Vec<u64>,
    selection: Option<Option<SelectionBox>>,
    markers: Option<Rc<super::markers::Markers>>,
    hover: Option<(Vec<u64>, Rc<super::markers::Markers>)>,
    object_outlines: Option<Rc<super::markers::Markers>>,
    spectrum_frames: Option<Rc<[super::hit::SpectrumFrame]>>,
    model_frames: Option<Rc<super::hit::ModelFrames>>,
    pub(super) hit_indicators: Option<Rc<[reshiki::atom_labels::Indicator]>>,
    pub(super) model_hit: Option<(super::World, f32, super::hit::SelectionHit)>,
    turn_model: Option<Option<usize>>,
    model_outline: Option<(u64, SelectionBox)>,
    model_fonts: usize,
    whole: bool,
    copy: Option<Rc<Document>>,
    /// Keyed by the dragged IDs alone: hovering reads the selection box of
    /// another selection during a drag.
    guides: Option<(Vec<u64>, Option<Rc<super::smart_guides::Layout>>)>,
    nmr: NmrCache,
    pub(super) scissors: Option<Box<super::ms_scissors::Analysis>>,
    foreground_orbital: Option<bool>,
    ring_interiors: Option<Rc<reshiki::editing::RingInteriors>>,
    resting_state_ink: Option<Vec<super::smart_guides::Bounds>>,
    cycle_hits: HashMap<u64, reshiki::cycles::HitLayout>,
    caption_sizes: Option<(usize, Option<Rc<super::hit::CaptionSizes>>)>,
    bond_target: super::hit::BondTargetCache,
    /// A linked edit and a rigid drag can exclude the very same molecule
    /// but need different paint bands around its model.
    remainder: Option<(Vec<u64>, bool, Option<Remainder>)>,
    /// The base scene of the objects that move together.
    moved_part: Option<(Vec<u64>, Rc<ScenePart>)>,
    figure: Option<(scene::FigureTarget<'static>, Option<Rc<FigurePlan>>)>,
    edit: Option<(u64, Option<EditPlan>)>,
    translation: Option<(Vec<u64>, Option<Rc<Translation>>)>,
    cell_members: Option<HashSet<u64>>,
    cell: Option<(u64, f32, Option<CellPlan>)>,
    contact: Option<(u64, Option<ContactPlan>)>,
    pub(super) moved_geometry: Option<SceneGeometryCache>,
    pub(super) preview: Option<Rc<super::paper::PreviewMemo>>,
    /// Orbital meshes registered when the scene was made: a new mesh
    /// changes the picture of an unchanged drawing.
    meshes: u64,
    /// A [`Frame`] compared the drawing and still holds it.
    compared: bool,
    #[cfg(test)]
    pub comparisons: usize,
    #[cfg(test)]
    pub cycle_hit_layouts: usize,
    #[cfg(test)]
    pub moved_part_builds: usize,
    #[cfg(test)]
    pub model_scene_updates: usize,
}

struct ProfileScene {
    hidden: (u64, usize),
    ink: Rc<[Primitive]>,
}

#[cfg(test)]
mod model_tests;

/// One draw of the canvas. It compares the drawing with the cached one as it
/// begins; the borrowed drawing cannot change before the draw ends.
pub(super) struct Frame<'a>(&'a RefCell<SceneCache>);

impl<'a> Frame<'a> {
    pub fn begin(cache: &'a RefCell<SceneCache>, doc: &Document) -> Self {
        let mut scene = cache.borrow_mut();
        scene.document(doc);
        scene.compared = true;
        Self(cache)
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        // A panic may unwind through a borrowed cache.
        if let Ok(mut scene) = self.0.try_borrow_mut() {
            scene.compared = false;
        }
    }
}

#[derive(Default)]
struct NmrCache {
    ink: Option<nmr::Ink>,
    #[cfg(test)]
    ink_builds: usize,
    entry: Option<(NmrKey, Rc<[nmr::Assignment]>)>,
    widths: nmr::WidthMemo,
}

struct NmrKey {
    nucleus: reshiki::nmr::Nucleus,
    rows: Vec<(u64, Option<u64>)>,
    mode: nmr::LabelMode,
    camera: [u32; 3],
    bounds: [u32; 4],
}

impl NmrKey {
    fn camera(camera: Camera) -> [u32; 3] {
        [
            camera.center.x.to_bits(),
            camera.center.y.to_bits(),
            camera.zoom.to_bits(),
        ]
    }

    fn bounds(bounds: Rectangle) -> [u32; 4] {
        [
            bounds.x.to_bits(),
            bounds.y.to_bits(),
            bounds.width.to_bits(),
            bounds.height.to_bits(),
        ]
    }

    fn rows<'a>(context: nmr::Context<'a>) -> impl Iterator<Item = (u64, Option<u64>)> + 'a {
        context
            .report
            .rows
            .iter()
            .map(|row| (row.atom_id, row.shift().map(f64::to_bits)))
    }

    fn matches(&self, context: nmr::Context<'_>, camera: Camera, bounds: Rectangle) -> bool {
        self.mode == context.mode
            && self.nucleus == context.report.nucleus
            && self.camera == Self::camera(camera)
            && self.bounds == Self::bounds(bounds)
            && self.rows.iter().copied().eq(Self::rows(context))
    }
}

impl SceneCache {
    fn document(&mut self, doc: &Document) {
        if self.compared {
            debug_assert!(self.document.as_ref() == Some(doc));
            return;
        }
        #[cfg(test)]
        {
            self.comparisons += 1;
        }
        let meshes = reshiki::models3d::surface::draw::generation();
        // Mesh registration is process-wide. A cube arriving in another tab
        // cannot change the scene, hit regions or bond targets of a flat drawing.
        let changed = self.document.as_ref() != Some(doc)
            || (!doc.models.is_empty() && self.meshes != meshes);
        // Orbital captions affect panel positions and the selection outline.
        let fonts = reshiki::style::font_generation();
        if changed || self.model_fonts != fonts {
            self.nmr.ink = None;
            self.nmr.entry = None;
            if self.model_fonts != fonts {
                self.nmr.widths = nmr::WidthMemo::default();
            }
            self.model_fonts = fonts;
            self.model_frames = None;
            self.model_hit = None;
            self.hit_indicators = None;
            self.model_outline = None;
        }
        if changed {
            let model_update = (self.meshes == meshes)
                .then(|| {
                    self.model_scene
                        .as_ref()?
                        .update(self.document.as_mut()?, doc)
                })
                .flatten();
            if model_update.is_none() {
                self.document = Some(doc.clone());
                self.model_scene = None;
                self.opacity = None;
            }
            #[cfg(test)]
            if model_update.is_some() {
                self.model_scene_updates += 1;
            }
            self.meshes = meshes;
            self.scene = model_update.map(Rc::from);
            self.profile_scene = None;
            self.stretch = None;
            self.stretch_key = None;
            self.ids.clear();
            self.selection = None;
            self.turn_model = None;
            self.markers = None;
            self.object_outlines = None;
            self.hover = None;
            self.spectrum_frames = None;
            self.whole = false;
            self.copy = None;
            self.guides = None;
            self.scissors = None;
            self.foreground_orbital = None;
            self.ring_interiors = None;
            self.resting_state_ink = None;
            self.cycle_hits.clear();
            self.caption_sizes = None;
            self.bond_target = Default::default();
            self.remainder = None;
            self.cell_members = None;
            self.table_ranges.clear();
            self.release_move();
        }
    }

    pub fn resting_state_ink(&mut self, doc: &Document) -> &[super::smart_guides::Bounds] {
        self.document(doc);
        self.resting_state_ink
            .get_or_insert_with(|| super::smart_guides::resting_state_ink(doc))
    }

    pub fn ring_at(&mut self, doc: &Document, point: reshiki::document::Point) -> Option<Vec<u64>> {
        self.document(doc);
        self.ring_interiors
            .get_or_insert_with(|| Rc::new(reshiki::editing::RingInteriors::new(doc)))
            .at(point)
    }

    pub fn bond_target(
        &mut self,
        doc: &Document,
        points: (super::World, super::World),
        source: (Option<u64>, Option<u64>),
        radius: f32,
        drawing: reshiki::chains::BondDrawing,
        tool: super::Tool,
    ) -> Result<super::hit::BondTarget, String> {
        let captions = self.caption_sizes(doc);
        self.bond_target.resolve(
            (doc, captions.as_deref()),
            points,
            source,
            radius,
            drawing,
            tool,
        )
    }

    /// Ordinary captions keep the same measured box across pointer positions.
    /// Table drawings retain their wrapped/clipped hit-testing path.
    pub fn caption_sizes(&mut self, doc: &Document) -> Option<Rc<super::hit::CaptionSizes>> {
        self.document(doc);
        let fonts = reshiki::style::font_generation();
        if self
            .caption_sizes
            .as_ref()
            .is_some_and(|(seen, _)| *seen != fonts)
        {
            self.caption_sizes = None;
            self.bond_target = Default::default();
        }
        self.caption_sizes
            .get_or_insert_with(|| {
                (
                    fonts,
                    (!doc.graphics.iter().any(|g| g.table.is_some())).then(|| {
                        doc.annotations
                            .iter()
                            .map(|_| std::cell::OnceCell::new())
                            .collect()
                    }),
                )
            })
            .1
            .clone()
    }

    pub fn cycle_hit(
        &mut self,
        doc: &Document,
        graphic: &reshiki::graphics::Graphic,
        point: reshiki::document::Point,
        radius: f32,
    ) -> bool {
        self.document(doc);
        if let Some(layout) = self.cycle_hits.get(&graphic.id) {
            return layout.hit(point, radius);
        }
        if !reshiki::cycles::HitLayout::may_hit(doc, graphic, point) {
            return false;
        }
        #[cfg(test)]
        let builds = &mut self.cycle_hit_layouts;
        self.cycle_hits
            .entry(graphic.id)
            .or_insert_with(|| {
                #[cfg(test)]
                {
                    *builds += 1;
                }
                reshiki::cycles::HitLayout::new(doc, graphic)
            })
            .hit(point, radius)
    }

    fn selected(&mut self, doc: &Document, ids: &[u64]) {
        self.document(doc);
        if self.ids != ids {
            self.ids = ids.to_vec();
            self.selection = None;
            self.turn_model = None;
            self.markers = None;
            self.object_outlines = None;
            self.copy = None;
            let selected: HashSet<_> = ids.iter().copied().collect();
            let all = doc.all_ids();
            self.whole = !all.is_empty() && all.iter().all(|id| selected.contains(id));
        }
    }

    pub fn whole_document(&mut self, doc: &Document, ids: &[u64]) -> bool {
        self.selected(doc, ids);
        self.whole
    }

    pub fn stretch(
        &mut self,
        doc: &Document,
        fixed: u64,
        moving: u64,
    ) -> Option<Rc<reshiki::editing::reference::Stretch>> {
        self.document(doc);
        let key = (fixed, moving);
        if self.stretch_key != Some(key) {
            self.stretch = reshiki::editing::reference::Stretch::new(doc, fixed, moving)
                .ok()
                .map(Rc::new);
            self.stretch_key = Some(key);
        }
        self.stretch.clone()
    }

    /// The selection extracted for a Ctrl/Cmd drag copy.
    pub fn copy(&mut self, doc: &Document, ids: &[u64]) -> Rc<Document> {
        self.selected(doc, ids);
        self.copy
            .get_or_insert_with(|| Rc::new(reshiki::editing::selection(doc, ids)))
            .clone()
    }

    /// The objects a drag of `ids` can snap to, measured once per drag.
    pub fn guides(
        &mut self,
        doc: &Document,
        ids: &[u64],
    ) -> Option<Rc<super::smart_guides::Layout>> {
        self.document(doc);
        if !matches!(&self.guides, Some((cached, _)) if cached == ids) {
            let layout = super::smart_guides::Layout::new(doc, ids).map(Rc::new);
            self.guides = Some((ids.to_vec(), layout));
        }
        self.guides.as_ref().and_then(|(_, layout)| layout.clone())
    }

    /// A cancelled drag leaves the document and selection unchanged, so its
    /// copy would otherwise stay until one of them changes.
    pub fn release_copy(&mut self) {
        self.copy = None;
    }

    #[cfg(test)]
    pub(super) fn retains_figure(&self) -> bool {
        matches!(self.figure, Some((_, Some(_))))
    }

    #[cfg(test)]
    pub(super) fn retains_edit(&self) -> bool {
        matches!(self.edit, Some((_, Some(_))))
    }

    pub(super) fn release_move(&mut self) {
        self.figure = None;
        self.edit = None;
        self.plots = Default::default();
        self.contact = None;
        self.cell = None;
        self.translation = None;
        self.moved_part = None;
        self.moved_geometry = None;
        self.preview = None;
    }

    /// Rear-opacity paint shared by rendering and picking for the same document,
    /// without the atoms shown as 3D models.
    pub fn opacity(&mut self, doc: &Document) -> Rc<Paint> {
        self.document(doc);
        self.opacity
            .get_or_insert_with(|| Rc::new(Paint::new(&reshiki::models3d::drawn(doc))))
            .clone()
    }

    /// The standalone artwork outlines, with the designated key object's own
    /// artwork skipped. A designation never changes the document, so the
    /// cached outlines are rebuilt when the key ids differ.
    pub fn object_outlines(
        &mut self,
        doc: &Document,
        ids: &[u64],
        key: &[u64],
    ) -> Rc<super::markers::Markers> {
        self.selected(doc, ids);
        if self.object_outlines_key != key {
            self.object_outlines = None;
            self.object_outlines_key = key.to_vec();
        }
        self.object_outlines
            .get_or_insert_with(|| {
                Rc::new(super::markers::Markers::object_outlines_with_key(
                    doc, ids, key,
                ))
            })
            .clone()
    }

    pub fn spectrum_frames(&mut self, doc: &Document) -> Rc<[super::hit::SpectrumFrame]> {
        self.document(doc);
        self.spectrum_frames
            .get_or_insert_with(|| super::hit::spectrum_frames(doc).into())
            .clone()
    }

    // The hover can change independently of the active selection and key.
    pub fn hover_markers(&mut self, doc: &Document, ids: Vec<u64>) -> Rc<super::markers::Markers> {
        self.document(doc);
        if let Some((last, markers)) = &self.hover
            && last == &ids
        {
            return markers.clone();
        }
        let markers = Rc::new(super::markers::Markers::hover(doc, &ids));
        self.hover = Some((ids, markers.clone()));
        markers
    }

    pub fn markers(&mut self, doc: &Document, ids: &[u64]) -> Rc<super::markers::Markers> {
        self.selected(doc, ids);
        self.markers
            .get_or_insert_with(|| Rc::new(super::markers::Markers::new(doc, ids)))
            .clone()
    }

    /// [`SceneCache::markers`], with the designated key object's ids drawn in
    /// the key color. A designation never changes the document, so the cached
    /// markers are rebuilt when the key ids differ.
    fn keyed_markers(
        &mut self,
        doc: &Document,
        ids: &[u64],
        key: &[u64],
    ) -> Rc<super::markers::Markers> {
        self.selected(doc, ids);
        if self.markers_key != key {
            self.markers = None;
            self.markers_key = key.to_vec();
        }
        self.markers
            .get_or_insert_with(|| Rc::new(super::markers::Markers::with_key(doc, ids, key)))
            .clone()
    }

    /// The retained markers and scene; `key` is the designated key object's
    /// ids, drawn in the key color, or empty without a designation.
    pub fn render(
        &mut self,
        doc: &Document,
        ids: &[u64],
        key: &[u64],
    ) -> (Rc<super::markers::Markers>, Rc<[Primitive]>) {
        let markers = self.keyed_markers(doc, ids, key);
        (markers, self.scene(doc))
    }

    pub fn render_without_profile_picture(
        &mut self,
        doc: &Document,
        ids: &[u64],
        hidden: (u64, usize),
        key: &[u64],
    ) -> (Rc<super::markers::Markers>, Rc<[Primitive]>) {
        let markers = self.keyed_markers(doc, ids, key);
        if let Some(scene) = &self.profile_scene
            && scene.hidden == hidden
        {
            return (markers, scene.ink.clone());
        }
        let ink: Rc<[_]> =
            scene::primitives_without_profile_picture(doc, hidden.0, hidden.1).into();
        self.profile_scene = Some(ProfileScene {
            hidden,
            ink: ink.clone(),
        });
        (markers, ink)
    }

    fn scene(&mut self, doc: &Document) -> Rc<[Primitive]> {
        let opacity = &mut self.opacity;
        let model_scene = &mut self.model_scene;
        self.scene
            .get_or_insert_with(|| {
                if doc.graphics.iter().any(|g| g.table.is_some()) {
                    let (ink, ranges) = scene::table::scene_with_ranges(doc);
                    self.table_ranges = ranges;
                    return ink.into();
                }
                let flat = reshiki::models3d::drawn(doc);
                let paint = opacity.get_or_insert_with(|| Rc::new(Paint::new(&flat)));
                if let Some((retained, primitives)) = scene::ModelScene::new(doc, &flat, paint) {
                    *model_scene = Some(retained);
                    return primitives;
                }
                scene::primitives_with_opacity(doc, &flat, paint).into()
            })
            .clone()
    }

    /// The drawing without the sorted `excluded` objects, which a preview
    /// redraws itself; `None` when they cannot be drawn apart.
    pub fn remainder(
        &mut self,
        doc: &Document,
        excluded: &[u64],
        split_model: bool,
    ) -> Option<Remainder> {
        self.document(doc);
        if !matches!(&self.remainder, Some((key, split, _)) if key == excluded && *split == split_model)
        {
            let part = ScenePart::remainder(doc, excluded, split_model, || self.scene(doc));
            self.remainder = Some((excluded.to_vec(), split_model, part));
        }
        self.remainder.as_ref()?.2.clone()
    }

    pub fn figure_plan(
        &mut self,
        doc: &Document,
        target: &scene::FigureTarget<'_>,
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<Rc<FigurePlan>> {
        self.document(doc);
        if let Some((key, plan)) = &self.figure
            && key == target
        {
            return plan.clone();
        }
        let plan = FigurePlan::new(doc, target, camera, bounds, self).map(Rc::new);
        self.moved_geometry = plan
            .as_ref()
            .map(|plan| SceneGeometryCache::for_figure(plan.selection));
        self.figure = Some((target.clone().into_owned(), plan.clone()));
        plan
    }

    pub fn edit_plan(&mut self, doc: &Document, id: u64) -> Option<&EditPlan> {
        self.document(doc);
        if !matches!(&self.edit, Some((key, _)) if *key == id) {
            let plan = EditPlan::with_resting(doc, id, || self.scene(doc));
            self.edit = Some((id, plan));
        }
        self.edit.as_ref()?.1.as_ref()
    }

    pub fn cell_member(&mut self, doc: &Document, id: u64) -> bool {
        self.document(doc);
        self.cell_members
            .get_or_insert_with(|| {
                doc.graphics
                    .iter()
                    .filter_map(|g| g.table.as_deref())
                    .flat_map(|t| &t.cells)
                    .flat_map(|c| c.members.iter().copied())
                    .collect()
            })
            .contains(&id)
    }

    pub fn cell_plan(&mut self, doc: &Document, id: u64, camera: Camera) -> Option<&CellPlan> {
        if !self.cell_member(doc, id) {
            return None;
        }
        if !matches!(&self.cell, Some((old, zoom, _)) if *old == id && *zoom == camera.zoom) {
            let scene = self.scene(doc);
            let plan = CellPlan::new(doc, id, camera, &scene, &self.table_ranges);
            self.cell = Some((id, camera.zoom, plan));
        }
        self.cell.as_ref()?.2.as_ref()
    }

    pub fn contact_plan(
        &mut self,
        base: &Document,
        draft: &Document,
        id: u64,
        camera: Camera,
    ) -> Option<&EditPlan> {
        self.document(base);
        if !matches!(&self.contact, Some((key, _)) if *key == id) {
            self.contact = Some((id, ContactPlan::new(base, id)));
        }
        self.contact
            .as_mut()?
            .1
            .as_mut()?
            .plan(base, draft, id, camera)
    }

    pub fn translation(&mut self, doc: &Document, ids: &[u64]) -> Option<Rc<Translation>> {
        self.document(doc);
        if let Some((old, plan)) = &self.translation
            && old == ids
        {
            return plan.clone();
        }
        let plan = Translation::new(doc, ids).map(Rc::new);
        self.translation = Some((ids.to_vec(), plan.clone()));
        plan
    }

    pub fn moved_part(&mut self, doc: &Document, ids: &[u64], part: &Document) -> Rc<ScenePart> {
        self.document(doc);
        if let Some((key, cached)) = &self.moved_part
            && key == ids
        {
            return cached.clone();
        }
        let cached = Rc::new(ScenePart::new(part));
        self.moved_part = Some((ids.to_vec(), cached.clone()));
        #[cfg(test)]
        {
            self.moved_part_builds += 1;
        }
        cached
    }

    #[cfg(test)]
    pub(super) fn retained_moved_scene(&self) -> Option<&[Primitive]> {
        self.moved_part
            .as_ref()
            .map(|(_, part)| part.scene.as_ref())
    }

    pub fn nmr_assignments(
        &mut self,
        doc: &Document,
        context: nmr::Context<'_>,
        camera: Camera,
        bounds: Rectangle,
    ) -> Rc<[nmr::Assignment]> {
        self.document(doc);
        if let Some((key, assignments)) = &self.nmr.entry
            && key.matches(context, camera, bounds)
        {
            return assignments.clone();
        }
        let key = NmrKey {
            nucleus: context.report.nucleus,
            rows: NmrKey::rows(context).collect(),
            mode: context.mode,
            camera: NmrKey::camera(camera),
            bounds: NmrKey::bounds(bounds),
        };
        let scene = self.scene(doc);
        let ink = self.nmr.ink.get_or_insert_with(|| {
            #[cfg(test)]
            {
                self.nmr.ink_builds += 1;
            }
            nmr::Ink::new(doc, &scene)
        });
        let assignments: Rc<[nmr::Assignment]> = ink
            .placements(context, camera, bounds, &mut self.nmr.widths)
            .into();
        self.nmr.entry = Some((key, assignments.clone()));
        assignments
    }

    // A transient drawing owns its geometry, but can share text measurements.
    pub fn nmr_preview(
        &mut self,
        ink: &nmr::Ink,
        context: nmr::Context<'_>,
        camera: Camera,
        bounds: Rectangle,
    ) -> Vec<nmr::Assignment> {
        ink.placements(context, camera, bounds, &mut self.nmr.widths)
    }

    pub fn foreground_orbital(&mut self, doc: &Document) -> bool {
        self.document(doc);
        *self
            .foreground_orbital
            .get_or_insert_with(|| super::hit::foreground_orbital(doc))
    }

    pub fn model_frames(&mut self, doc: &Document) -> Rc<super::hit::ModelFrames> {
        self.document(doc);
        self.model_frames
            .get_or_insert_with(|| Rc::new(super::hit::ModelFrames::new(doc)))
            .clone()
    }

    // The whole-molecule and live-link checks depend on selection, not
    // on the pointer position, modifiers or which frame has focus.
    pub fn turn_model(&mut self, doc: &Document, ids: &[u64]) -> Option<usize> {
        self.selected(doc, ids);
        *self.turn_model.get_or_insert_with(|| {
            let selected = reshiki::models3d::whole_molecule(doc, ids)?;
            let first = *selected.first()?;
            let index = doc.models.iter().position(|model| model.contains(first))?;
            let model = doc.models.get(index)?;
            // Both lists follow drawing order, including after a source edit.
            (model.linked_ids(doc) == selected).then_some(index)
        })
    }

    pub fn model_outline(
        &mut self,
        doc: &Document,
        id: u64,
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<SelectionBox> {
        self.document(doc);
        if let Some((atom, outline)) = self.model_outline
            && atom == id
        {
            return Some(outline.with_view(camera, bounds));
        }
        let outline = SelectionBox::model_view(doc, id, camera, bounds)?;
        self.model_outline = Some((id, outline));
        Some(outline)
    }

    pub fn selection(
        &mut self,
        doc: &Document,
        ids: &[u64],
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<SelectionBox> {
        self.selected(doc, ids);
        self.selection
            .get_or_insert_with(|| SelectionBox::new(doc, ids, camera, bounds))
            .map(|selection| selection.with_view(camera, bounds))
    }
}

#[cfg(test)]
mod cycle_tests;
#[cfg(test)]
mod tests;
