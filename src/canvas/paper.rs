//! The drawing paper, layer by layer: background, the document as the active gesture would leave it, the document, then editing overlays.

mod bond_text;
mod draft;
mod fragment;
pub(super) use fragment::{CellPlan, ContactPlan, EditPlan, FigurePlan, Remainder, ScenePart};
#[cfg(test)]
pub(super) use fragment::{EDIT_CACHE, LAYOUT_BUILDS, SPLIT};
mod geometry;
pub(super) use geometry::SceneGeometryCache;
mod memo;
pub(super) use memo::Preview as PreviewMemo;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod orbital_tests;
mod overlays;
#[cfg(test)]
mod review_tests;
pub(super) use overlays::OrbitGuideCache;
#[cfg(test)]
pub(super) use overlays::outdated_badge_area;
pub(crate) use overlays::{BondChangeKind, BondChangeMark, draw_bond_changes};
mod placement;
mod translation;
pub(super) use translation::Translation;
#[cfg(test)]
mod preview_tests;

use super::render::{draw_document, draw_primitives};
use super::smart_guides::Guide;
use super::{
    Camera, MoleculeCanvas, State, Tool, World, layered, markers, models3d, pages, smart_guides,
};
use fragment::Fragment;
use iced::{Color, Point, Rectangle, mouse};
use reshiki::document::Document;
use std::borrow::Cow;
use std::cell::OnceCell;

#[cfg(test)]
thread_local! {
    pub(in crate::canvas) static MOVE_CANDIDATES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
    pub(in crate::canvas) static TRANSLATION_COPIES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
}

/// Space above the paper's bottom edge occupied by the hint strip and its gap.
pub(crate) const HINT_STRIP_HEIGHT_PX: f32 = 34.;

/// The document as the in-progress gesture would leave it, plus its transient decorations.
struct Draft<'d> {
    preview: Cow<'d, Document>,
    bond_preview: Option<Document>,
    ring_selection: Option<Vec<u64>>,
    chain_badge: Option<(World, String, bool)>,
    template_notice: Option<(String, bool)>,
    rejection: Option<reshiki::editing::RingRejection>,
    translation: Option<World>,
    /// Only the selected records' coordinates changed. A split still needs
    /// independent ink and paint-order clearance at the current offset.
    direct_translation: bool,
    /// The resolved move offset, absent when fusion, seating or a drop
    /// rewrote the candidate. Attachment reconciliation still follows.
    move_delta: Option<World>,
    smart: Vec<Guide>,
    /// Where a part would join a catalytic cycle if dropped now.
    cycle_drop: Option<reshiki::cycles::Target>,
    /// The joint a moving equipment piece would snap to.
    seat_hint: Option<SeatHint>,
}

/// A joint a drag or placement snaps to: its mouth, its radius in world
/// units, whether it seats as is, and what releasing does.
struct SeatHint {
    at: World,
    radius: f32,
    fits: bool,
    text: String,
}

impl SeatHint {
    fn new(doc: &Document, snap: &reshiki::equipment::solve::Snap) -> Self {
        use reshiki::equipment::solve::Offer;
        let p = snap.at;
        Self {
            at: World::new(p[0] as f32, p[1] as f32),
            radius: (snap.target.diameter() / 2.) as f32,
            fits: matches!(snap.offer, Offer::Seat | Offer::Clip),
            text: crate::app::equipment::snap_text(doc, snap),
        }
    }
}

struct SelectionPreview<'a> {
    document: &'a Document,
    ids: &'a [u64],
    translation: Option<World>,
    figure_camera: Option<Camera>,
    artwork_offset: Option<World>,
    memo: Option<&'a PreviewMemo>,
    ink: &'a [(World, World)],
}

impl<'d> Draft<'d> {
    fn new(base: &'d Document) -> Self {
        Self {
            preview: Cow::Borrowed(base),
            bond_preview: None,
            ring_selection: None,
            chain_badge: None,
            template_notice: None,
            rejection: None,
            translation: None,
            direct_translation: false,
            move_delta: None,
            smart: Vec::new(),
            cycle_drop: None,
            seat_hint: None,
        }
    }

    /// The memo only takes ownership of a draft that already owns its drawing.
    fn freeze(self) -> Draft<'static> {
        Draft {
            preview: Cow::Owned(self.preview.into_owned()),
            bond_preview: self.bond_preview,
            ring_selection: self.ring_selection,
            chain_badge: self.chain_badge,
            template_notice: self.template_notice,
            rejection: self.rejection,
            translation: self.translation,
            direct_translation: self.direct_translation,
            move_delta: self.move_delta,
            smart: self.smart,
            cycle_drop: self.cycle_drop,
            seat_hint: self.seat_hint,
        }
    }
}

fn reconcile_preview(doc: &mut Document, base: &Document) {
    reshiki::arrow_anchors::reconcile(doc);
    reshiki::arrow_labels::reconcile(doc, base);
    reshiki::shape_text::reconcile_changes(doc, base);
}

impl MoleculeCanvas<'_> {
    #[cfg(test)]
    pub(super) fn pointer_preview_document(&self, state: &State, bounds: Rectangle) -> Document {
        let mut draft = Draft::new(self.doc);
        self.preview_pointer_edits(&mut draft, state, bounds);
        let mut doc = draft.preview.into_owned();
        reconcile_preview(&mut doc, self.doc);
        doc
    }

    /// The drawing copy an Atom tool drag shows.
    #[cfg(test)]
    pub(super) fn bonded_atom_preview_document(
        &self,
        state: &State,
        bounds: Rectangle,
    ) -> Document {
        let mut draft = Draft::new(self.doc);
        self.preview_bonded_atom(&mut draft, state, bounds);
        draft.preview.into_owned()
    }

    /// The drawing copy a model turn or morph shows.
    #[cfg(test)]
    pub(super) fn model_preview_document(&self, state: &State, bounds: Rectangle) -> Document {
        let mut draft = Draft::new(self.doc);
        self.preview_model(&mut draft, state, bounds);
        draft.preview.into_owned()
    }

    fn build_preview<'d>(
        &self,
        base: &'d Document,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
    ) -> Draft<'d> {
        #[cfg(test)]
        if matches!(state.gesture, Some(super::Gesture::Move { .. })) {
            MOVE_CANDIDATES.update(|n| n + 1);
        }
        let mut draft = Draft::new(base);
        self.preview_tilt(&mut draft, state, bounds);
        self.preview_model(&mut draft, state, bounds);
        self.preview_chain(&mut draft, frame, state, bounds);
        self.preview_pointer_edits(&mut draft, state, bounds);
        self.preview_transform(&mut draft, state, bounds);
        self.preview_ring(&mut draft, state, bounds);
        self.preview_ring_preset(&mut draft, state, bounds);
        self.preview_template(&mut draft, frame, state, bounds);
        self.preview_piece(&mut draft, state, bounds);
        self.preview_icon(&mut draft, state, bounds);
        self.preview_connect(&mut draft, state);
        self.preview_piece_handle(&mut draft, state, bounds);
        self.preview_move(&mut draft, state, bounds);
        self.preview_region(&mut draft, state, bounds);
        self.preview_delocalized_ring(&mut draft, state, bounds);
        self.preview_bonded_atom(&mut draft, state, bounds);
        self.preview_bond(&mut draft, frame, state, bounds);
        if let Cow::Owned(doc) = &mut draft.preview {
            reconcile_preview(doc, base);
        }
        if let Some(id) = self.hidden_annotation {
            draft.preview.to_mut().annotations.retain(|a| a.id != id);
        }
        draft
    }

    pub(super) fn draw_paper(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        self.draw_background(frame, state, bounds);
        let scissors = self.scissors_preview(state);
        let base = self.joining.map(|(j, _)| &j.base).unwrap_or(self.doc);
        let inputs = memo::Inputs::new(self, state, bounds);
        // The test reference draws each complete preview from scratch.
        #[cfg(test)]
        let inputs = inputs.filter(|_| fragment::SPLIT.with(std::cell::Cell::get));
        let previous = inputs.as_ref().and_then(|inputs| {
            state
                .scene
                .borrow()
                .preview
                .as_ref()
                .filter(|record| record.matches(inputs, self.piece))
                .cloned()
        });
        let reuse = previous.is_some();
        let (memo, live) = if let Some(record) = previous {
            (Some(record), None)
        } else {
            let draft = inputs
                .as_ref()
                .and_then(|_| self.translation_preview(base, state, bounds))
                .unwrap_or_else(|| self.build_preview(base, frame, state, bounds));
            // The rejected template and bond paths can draw directly into the
            // frame. Those paths leave the draft borrowed and stay live.
            match inputs {
                Some(inputs) if matches!(draft.preview, Cow::Owned(_)) => (
                    Some(PreviewMemo::new(inputs, self.piece, draft.freeze())),
                    None,
                ),
                _ => (None, Some(draft)),
            }
        };
        state.scene.borrow_mut().preview = memo.clone();
        let draft = memo.as_ref().map(|record| &record.draft).or(live.as_ref());
        let Some(draft) = draft else { return };
        let Draft {
            preview,
            bond_preview,
            ring_selection,
            chain_badge,
            template_notice,
            rejection,
            translation,
            direct_translation,
            move_delta,
            smart,
            cycle_drop,
            seat_hint,
        } = draft;
        let selected = if self.active_model_view(state).is_some() {
            &[]
        } else {
            ring_selection
                .as_deref()
                .unwrap_or_else(|| self.drawing_selected())
        };
        let nmr_ids = self
            .nmr
            .map(|context| context.marker_ids())
            .unwrap_or_default();
        let cached_camera = (self.hidden_annotation.is_none()
            && (translation.is_some()
                || matches!(preview, Cow::Borrowed(doc) if std::ptr::eq(*doc, self.doc))
                || (!*direct_translation || *move_delta == Some(World::default()))
                    && memo.as_ref().map_or_else(
                        || preview.as_ref() == self.doc,
                        |record| {
                            *record
                                .matches_document
                                .get_or_init(|| preview.as_ref() == self.doc)
                        },
                    )))
        .then(|| {
            let delta = translation.unwrap_or_default();
            Camera {
                center: self.camera.center.offset(-delta.x, -delta.y),
                ..self.camera
            }
        });
        #[cfg(test)]
        let cached_camera = cached_camera.filter(|_| fragment::SPLIT.get());
        let preview = preview.as_ref();
        models3d::begin(preview);
        let mut rotation_ink = Vec::new();
        let rotating = matches!(&state.gesture, Some(super::Gesture::Transform(drag)) if matches!(drag.handle, super::Handle::Rotate));
        let moving = matches!(state.gesture, Some(super::Gesture::Move { .. }));
        let edited_id = match &state.gesture {
            Some(
                super::Gesture::ArrowHandle { id, .. } | super::Gesture::GraphicPoint { id, .. },
            ) => Some(*id),
            Some(super::Gesture::PathPoint(drag)) => Some(drag.id),
            Some(super::Gesture::Move { ids, .. }) => match ids.as_slice() {
                [id] => Some(*id),
                _ => None,
            },
            _ => None,
        };
        let live_fragment = OnceCell::new();
        let fragment_cache = memo
            .as_ref()
            .map_or(&live_fragment, |record| &record.fragment);
        // Playback can highlight the source scheme and replace a picture in the plot.
        // Check the live overlay even when the cursor and draft memo are unchanged.
        let fragment = if cached_camera.is_some()
            || rotating
            || (self.graphics.profile_animation.is_some()
                && matches!(
                    state.gesture,
                    Some(super::Gesture::Move { .. } | super::Gesture::MoveModelView { .. })
                )) {
            None
        } else {
            fragment_cache
                .get_or_init(|| {
                    let mut cache = state.scene.borrow_mut();
                    let target = match &state.gesture {
                        Some(super::Gesture::Move { ids, .. }) => {
                            Some(reshiki::scene::FigureTarget::Artwork(Cow::Borrowed(ids)))
                        }
                        Some(super::Gesture::MoveModelView { id, .. }) => {
                            Some(reshiki::scene::FigureTarget::ModelView(*id))
                        }
                        _ => None,
                    };
                    // A group member may have left its group, clearing move_delta.
                    // All these edits paint the reconciled candidate in place.
                    let edit = edited_id.filter(|_| {
                        !moving
                            || move_delta.is_some()
                            || (self.doc.groups != preview.groups
                                && seat_hint.is_none()
                                && cycle_drop.is_none())
                    });
                    #[cfg(test)]
                    let edit = edit.filter(|_| SPLIT.get() && EDIT_CACHE.get());
                    let edit = edit.filter(|_| {
                        self.graphics.profile_animation.is_none()
                            && self.joining.is_none()
                            && self.hidden_annotation.is_none()
                    });
                    if memo.is_some()
                        && let Some((target, delta)) = target.zip(*move_delta)
                        && let Some(plan) =
                            cache.figure_plan(self.doc, &target, self.camera, bounds)
                    {
                        let fragment = if *direct_translation {
                            plan.translated(self.camera, delta)
                        } else {
                            plan.at(&target, self.doc, preview, self.camera, delta)
                        };
                        return fragment.or_else(|| {
                            // A single atom can translate rigidly in clear space and
                            // still need the touched figure's ordered paint on this move.
                            cache
                                .contact_plan(self.doc, preview, edit?, self.camera)?
                                .at(self.doc, preview, self.camera)
                        });
                    }
                    if let Some(id) = edit {
                        return Fragment::edit(
                            &mut cache,
                            self.doc,
                            preview,
                            self.camera,
                            id,
                            *move_delta,
                        );
                    }
                    Fragment::new(&mut cache, self.doc, preview, self.camera, *move_delta)
                })
                .as_ref()
        };
        #[cfg(test)]
        super::performance::DRAG_ROUTES.with(|routes| {
            let mut counts = routes.get();
            let route = match fragment {
                Some(f) if f.figure.is_some() => 1,
                Some(f) if f.shift.is_some() => 2,
                Some(_) => 3,
                None if cached_camera.is_some() => 0,
                None => 4,
            };
            counts[route] += 1;
            routes.set(counts);
        });
        let shifted_camera = fragment
            .and_then(|fragment| fragment.shift)
            .map(|delta| Camera {
                center: self.camera.center.offset(-delta.x, -delta.y),
                ..self.camera
            });
        let full_scene = || {
            let cache_plots = state.gesture.is_some() && self.graphics.profile_animation.is_none();
            #[cfg(test)]
            let cache_plots = cache_plots && SPLIT.get();
            if cache_plots {
                state.scene.borrow().plots.scene(preview)
            } else {
                reshiki::scene::primitives(preview)
            }
        };
        let mut preview_ink = None;
        if let Some(fragment) = fragment {
            self.reserve_result_label_ink(frame, &fragment.remainder.scene, self.camera, bounds);
            if !self.reviewing_pair && fragment.figure.is_none() {
                let live_markers;
                let markers = if let Some(record) = &memo {
                    record.markers(selected, self.key_object).as_ref()
                } else {
                    live_markers = markers::Markers::with_key(preview, selected, self.key_object);
                    &live_markers
                };
                frame.split();
                markers.draw_selection(frame, self.camera, bounds, &nmr_ids);
            }
            // Its markers are empty: the preview's markers lie below both parts.
            let mut remainder = fragment.remainder.geometry.borrow_mut();
            remainder.adopt(&fragment.remainder.scene, &state.geometry.borrow());
            remainder.draw(
                frame,
                (
                    fragment.remainder.markers.clone(),
                    fragment.remainder.scene.clone(),
                ),
                (self.camera, bounds),
                None,
                &[],
                self.reviewing_pair,
            );
            drop(remainder);
            let draw_band = |frame: &mut layered::Frame<'_>, band: &ScenePart| {
                self.reserve_result_label_ink(frame, &band.scene, self.camera, bounds);
                let mut geometry = band.geometry.borrow_mut();
                geometry.adopt(&band.scene, &state.geometry.borrow());
                geometry.draw(
                    frame,
                    (band.markers.clone(), band.scene.clone()),
                    (self.camera, bounds),
                    None,
                    &[],
                    self.reviewing_pair,
                );
            };
            if let Some(peers) = &fragment.peers {
                draw_band(frame, peers);
            }
            if let Some(camera) = shifted_camera {
                self.reserve_result_label_ink(frame, &fragment.scene, camera, bounds);
                let mut cache = state.scene.borrow_mut();
                let moved = cache
                    .moved_geometry
                    .get_or_insert_with(SceneGeometryCache::with_pan_margin);
                // A rigid shift paints the part in its resting coordinates.
                moved.adopt(&fragment.scene, &state.geometry.borrow());
                moved.draw(
                    frame,
                    (
                        fragment.figure.as_ref().map_or_else(
                            || fragment.remainder.markers.clone(),
                            |plan| plan.markers.clone(),
                        ),
                        fragment.scene.clone(),
                    ),
                    (camera, bounds),
                    Some(self.camera),
                    if fragment.figure.is_some() {
                        &nmr_ids
                    } else {
                        &[]
                    },
                    self.reviewing_pair,
                );
            } else if let Some(record) = &memo
                && self.tool == Tool::Equipment
            {
                self.reserve_result_label_ink(frame, &fragment.scene, self.camera, bounds);
                record.geometry.borrow_mut().draw(
                    frame,
                    (fragment.remainder.markers.clone(), fragment.scene.clone()),
                    (self.camera, bounds),
                    None,
                    &[],
                    self.reviewing_pair,
                );
            } else {
                self.reserve_result_label_ink(frame, &fragment.scene, self.camera, bounds);
                draw_primitives(frame, &fragment.scene, self.camera, bounds, 0.);
            }
            if let Some(after) = &fragment.after {
                draw_band(frame, after);
            }
            if self.nmr.is_some() {
                let mut ink = super::nmr::Ink::new(preview, &fragment.remainder.scene);
                for band in [&fragment.peers, &fragment.after].into_iter().flatten() {
                    ink.add_strokes(&band.scene, World::default());
                }
                ink.add_strokes(&fragment.scene, fragment.shift.unwrap_or_default());
                preview_ink = Some(ink);
            }
        } else if let Some(camera) = cached_camera {
            let animation = self
                .graphics
                .profile_animation
                .filter(|_| translation.is_none() && state.gesture.is_none());
            // A playing or turned path animation hides its still frame and
            // draws its own ink: the rest of the scene stays cached.
            let path = self
                .path_animation_ink(state, bounds)
                .filter(|_| translation.is_none());
            let (markers, scene) = {
                let mut cache = state.scene.borrow_mut();
                let hidden = animation
                    .and_then(|view| view.hidden_picture)
                    .or(path.as_ref().map(|(id, ..)| (*id, 0)));
                match hidden {
                    Some(hidden) => cache.render_without_profile_picture(
                        self.doc,
                        selected,
                        hidden,
                        self.key_object,
                    ),
                    None => {
                        let (markers, original) = cache.render(self.doc, selected, self.key_object);
                        (markers, scissors.unwrap_or(original))
                    }
                }
            };
            self.reserve_result_label_ink(frame, &scene, camera, bounds);
            if rotating {
                rotation_ink = reshiki::scene::label_ink_boxes(&scene);
            }
            // A live path animation paints in its own place: the scene below
            // its slot, its frame, then the scene above.
            let split = path.as_ref().and_then(|(id, ..)| {
                let g = self.doc.graphics.iter().find(|g| g.id == *id)?;
                state.path_slot.borrow_mut().split(&scene, g)
            });
            let (below, above) = match split {
                Some((below, above)) => (below, Some(above)),
                None => (scene, None),
            };
            state.geometry.borrow_mut().draw(
                frame,
                (markers, below),
                (camera, bounds),
                translation.map(|_| self.camera),
                &nmr_ids,
                self.reviewing_pair,
            );
            if let Some(animation) = animation {
                draw_primitives(frame, animation.ink, camera, bounds, 0.);
            }
            match &path {
                Some((_, ink, true)) => {
                    models3d::coarse(
                        matches!(state.gesture, Some(super::Gesture::TurnPath(_))),
                        || draw_primitives(frame, ink, camera, bounds, 0.),
                    );
                }
                Some((_, ink, false)) => draw_primitives(frame, ink, camera, bounds, 0.),
                None => {}
            }
            if let Some(above) = above {
                let slot = &mut *state.path_slot.borrow_mut();
                slot.above.draw(
                    frame,
                    (slot.no_markers.clone(), above),
                    (camera, bounds),
                    None,
                    &[],
                    self.reviewing_pair,
                );
            }
        } else if let Some(record) = &memo
            && reuse
        {
            // Match the retained scene’s transparent layer above the page.
            frame.split();
            if !self.reviewing_pair {
                record.markers(selected, self.key_object).draw_selection(
                    frame,
                    self.camera,
                    bounds,
                    &nmr_ids,
                );
            }
            let scene = record.whole.get_or_init(|| full_scene().into());
            preview_ink = self.nmr.map(|_| super::nmr::Ink::new(preview, scene));
            self.reserve_result_label_ink(frame, scene, self.camera, bounds);
            draw_primitives(frame, scene, self.camera, bounds, 0.);
        } else {
            frame.split();
            if !self.reviewing_pair {
                markers::Markers::with_key(preview, selected, self.key_object).draw_selection(
                    frame,
                    self.camera,
                    bounds,
                    &nmr_ids,
                );
            }
            let scene = full_scene();
            preview_ink = self.nmr.map(|_| super::nmr::Ink::new(preview, &scene));
            if rotating {
                rotation_ink = reshiki::scene::label_ink_boxes(&scene);
            }
            if self.result_label.is_some() {
                self.reserve_result_label_ink(frame, &scene, self.camera, bounds);
            }
            draw_primitives(frame, &scene, self.camera, bounds, 0.);
        }
        if let Some(drawing) = bond_preview {
            draw_document(frame, drawing, self.camera, bounds);
        }
        models3d::end();
        // Resolve drawing ink before compositing the moving selection handles.
        // Both the ordered and retained painters then sample an axis crossed by
        // an antialiased handle in the same layer order.
        if let Some(id) = edited_id
            && ((moving && !self.doc.groups.is_empty())
                || state.scene.borrow_mut().cell_member(self.doc, id))
        {
            frame.split();
        }
        if let Some(context) = self.nmr {
            let mut cache = state.scene.borrow_mut();
            if let Some(camera) = cached_camera {
                // For a whole-sheet drag the same shifted camera paints both layers.
                let labels = cache.nmr_assignments(self.doc, context, camera, bounds);
                super::nmr::draw_assignments(frame, selected, &labels);
            } else if let Some(ink) = preview_ink {
                let labels = cache.nmr_preview(&ink, context, self.camera, bounds);
                super::nmr::draw_assignments(frame, selected, &labels);
            }
        }
        self.draw_outdated_models(state, frame, preview, bounds);
        self.draw_path_animation_bars(frame, state, bounds);
        draw_bond_changes(frame, preview, &self.bond_changes, self.camera, bounds);
        self.draw_editor_markers(frame, preview, bounds);
        self.draw_cycle_drop(frame, cycle_drop.as_ref(), bounds);
        self.draw_seat_hint(frame, seat_hint.as_ref(), bounds);
        self.draw_pull_out(frame, state, bounds);
        self.draw_orbital_target(frame, state, bounds);
        self.draw_mark_orbit(frame, state, preview, bounds);
        self.draw_arrow_handles(frame, preview, selected, bounds);
        self.draw_piece_handles(frame, preview, selected, state, bounds);
        self.draw_tube_bend_handle(frame, state, bounds);
        self.draw_arrow_targets(frame, state, bounds, cursor);
        self.draw_notices(
            frame,
            state,
            bounds,
            template_notice,
            chain_badge,
            rejection,
        );
        self.draw_edit_points(frame, preview, selected, bounds);
        if self
            .draw_gesture_overlay(frame, state, bounds, cursor)
            .is_break()
        {
            return;
        }
        self.draw_erase_cursor(frame, state, bounds, cursor);
        self.draw_selection(
            frame,
            state,
            bounds,
            SelectionPreview {
                document: preview,
                ids: selected,
                translation: cached_camera.map(|_| translation.unwrap_or_default()),
                figure_camera: shifted_camera
                    .filter(|_| fragment.is_some_and(|f| f.figure.is_some())),
                artwork_offset: cached_camera
                    .map(|_| translation.unwrap_or_default())
                    .or_else(|| {
                        let delta = (*move_delta)?;
                        let retained_figure = fragment.is_some_and(|f| f.figure.is_some());
                        let rigid_artwork = seat_hint.is_none()
                            && cycle_drop.is_none()
                            && self.doc.graphics.iter().all(|g| {
                                (g.piece.is_none() && g.cycle.is_none() && g.leader.is_none())
                                    || !selected.contains(&g.id)
                            })
                            && self
                                .doc
                                .arrows
                                .iter()
                                .all(|a| !a.is_attached() || !selected.contains(&a.id));
                        (retained_figure || rigid_artwork).then_some(delta)
                    }),
                memo: memo.as_deref(),
                ink: &rotation_ink,
            },
        );
        self.draw_tilt_bounds(frame, preview, selected, bounds);
        if let Some(camera) =
            cached_camera.or_else(|| fragment.filter(|f| f.figure.is_some()).map(|_| self.camera))
        {
            let mut scene = state.scene.borrow_mut();
            smart_guides::draw_resting_states(
                frame,
                scene.resting_state_ink(self.doc),
                camera,
                bounds,
            );
        } else {
            let live = OnceCell::new();
            let ink = memo
                .as_ref()
                .map_or(&live, |record| &record.resting_state_ink);
            smart_guides::draw_resting_states(
                frame,
                ink.get_or_init(|| smart_guides::resting_state_ink(preview)),
                self.camera,
                bounds,
            );
        }
        self.draw_model_generation(frame, bounds, iced::time::Instant::now());
        self.draw_result_label(frame, bounds);
        // Above the selection, so that gap labels stay legible.
        smart_guides::draw(
            frame,
            smart,
            self.camera,
            bounds,
            self.guides.unit,
            self.doc.canvas_theme.is_dark(),
        );
        smart_guides::draw_arrow_label_gaps(
            frame,
            preview,
            selected,
            self.camera,
            bounds,
            self.guides.unit,
            self.doc.canvas_theme.is_dark(),
        );
    }

    fn draw_background(&self, frame: &mut layered::Frame<'_>, state: &State, bounds: Rectangle) {
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
        if let Some(layout) = &self.doc.page_layout {
            pages::draw(frame, layout, self.camera, bounds);
        }
        if self.grid {
            state.grid.borrow_mut().draw(
                frame,
                self.camera,
                bounds,
                self.doc.drawing_style.bond_length_world,
                self.doc.canvas_theme.is_dark(),
            );
        }
        self.guides.draw_crosshair(
            frame,
            self.camera,
            state
                .cursor
                .filter(|p| bounds.contains(*p))
                .map(|p| Point::new(p.x - bounds.x, p.y - bounds.y)),
        );
    }
}
