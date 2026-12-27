//! Previews of drags that edit the draft document directly (tilts, pointer edits, transforms and moves) or select a region.

use super::Draft;
use crate::canvas::hit::region_selection;
use crate::canvas::snapping::arrow_endpoint;
use crate::canvas::{Gesture, MoleculeCanvas, State, Tool, World, models3d, pick, tilt};
use iced::{Point, Rectangle};
use reshiki::arrows::ArrowHandle;
use reshiki::graphics::GraphicKind;
use std::borrow::Cow;

impl MoleculeCanvas<'_> {
    #[cfg(test)]
    pub(crate) fn piece_handle_drag_candidate(
        doc: &reshiki::document::Document,
        id: u64,
        handle: reshiki::equipment::solve::adjust::Handle,
        to: World,
    ) -> reshiki::document::Document {
        let mut canvas =
            crate::canvas::tests::chain_canvas(doc, crate::canvas::ChainMode::Straight);
        canvas.tool = Tool::Select;
        let bounds = Rectangle::with_size(iced::Size::new(1200., 1200.));
        let state = State {
            gesture: Some(Gesture::PieceHandle {
                id,
                start: World::new(handle.at[0] as f32, handle.at[1] as f32),
                handle,
            }),
            cursor: Some(canvas.camera.screen(to, bounds)),
            ..Default::default()
        };
        let mut draft = Draft::new(doc);
        canvas.preview_piece_handle(&mut draft, &state, bounds);
        draft.preview.into_owned()
    }

    /// The document shown by a normal Select drag and the edit its release emits.
    #[cfg(test)]
    pub(crate) fn select_drag_candidate(
        doc: &reshiki::document::Document,
        ids: &[u64],
        from: World,
        to: World,
        zoom: f32,
    ) -> (
        reshiki::document::Document,
        Option<reshiki::cycles::Target>,
        crate::canvas::Edit,
    ) {
        use iced::widget::canvas::Program;
        use iced::{Event, Size, Vector, mouse};

        let mut canvas =
            crate::canvas::tests::chain_canvas(doc, crate::canvas::ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.selected = ids;
        canvas.smart_guides = false;
        canvas.camera.center = from.lerp(to, 0.5);
        canvas.camera.zoom = zoom;
        let bounds = Rectangle::new(
            Point::new(20., 30.),
            Size::new(
                ((to.x - from.x).abs() + 1000.) * zoom,
                ((to.y - from.y).abs() + 1000.) * zoom,
            ),
        );
        let end = canvas.camera.screen(to, bounds) + Vector::new(bounds.x, bounds.y);
        let mut state = State {
            gesture: Some(Gesture::Move {
                start: from,
                ids: ids.to_vec(),
                clicked: ids.to_vec(),
            }),
            cursor: Some(end),
            ..Default::default()
        };
        let mut draft = Draft::new(doc);
        canvas.preview_move(&mut draft, &state, bounds);
        let edit = canvas
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(end),
            )
            .and_then(|action| action.into_inner().0)
            .expect("a normal Select drag releases one edit");
        (draft.preview.into_owned(), draft.cycle_drop, edit)
    }

    pub(super) fn preview_tilt(&self, draft: &mut Draft<'_>, state: &State, bounds: Rectangle) {
        let Draft {
            preview,
            ring_selection,
            template_notice,
            ..
        } = draft;
        if let (Some(Gesture::Tilt(drag)), Some(p)) = (&state.gesture, state.cursor)
            && self.tool == Tool::Tilt
        {
            let (x, y) = drag.angles(
                Point::new(p.x - bounds.x, p.y - bounds.y),
                state.modifiers.shift(),
            );
            tilt::apply(preview.to_mut(), &drag.ids, x, y);
            *ring_selection = Some(drag.ids.clone());
            let (x, y) = (tilt::wrap(x), tilt::wrap(y));
            *template_notice = Some((
                format!("3D tilt · X {x:+.0}° · Y {y:+.0}° · Shift snaps · Esc cancels"),
                true,
            ));
        }
    }

    /// A 3D model being moved, turned, or morphed in from its drawing.
    pub(super) fn preview_model(&self, draft: &mut Draft<'_>, state: &State, bounds: Rectangle) {
        let Draft {
            preview,
            template_notice,
            ..
        } = draft;
        if let (Some(Gesture::MoveModelView { id, start }), Some(p)) =
            (&state.gesture, state.cursor)
        {
            let end = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            if start.distance(end) >= self.camera.world_len(pick::CLICK_SLOP_PX) {
                let delta = models3d::model_move_delta(*start, end, state.modifiers.shift());
                draft.move_delta = Some(delta);
                let doc = preview.to_mut();
                reshiki::models3d::translate(doc, &[*id], delta);
                if !doc.molecule_names.is_empty()
                    && let Some(model) = reshiki::models3d::model_of(doc, *id)
                {
                    let ids = model.linked_ids(doc);
                    reshiki::molecule_names::preview_layout(doc, &ids);
                }
                if !doc.compound_numbers.is_empty() {
                    reshiki::compound_numbers::preview_layout(doc, self.doc);
                }
            }
        } else if let (Some(Gesture::Turn(turn)), Some(p)) = (&state.gesture, state.cursor) {
            let point = Point::new(p.x - bounds.x, p.y - bounds.y);
            models3d::preview_turn(preview.to_mut(), turn, point, state.modifiers.shift());
            *template_notice = Some((
                "Drag to rotate · Shift-drag to roll · Double-click to reset".into(),
                true,
            ));
        } else if let (Some(Gesture::TurnMo(turn)), Some(p)) = (&state.gesture, state.cursor) {
            let point = Point::new(p.x - bounds.x, p.y - bounds.y);
            let rotation = turn.rotation_at(point, state.modifiers.shift());
            if let Some(g) = preview
                .to_mut()
                .graphics
                .iter_mut()
                .find(|g| g.id == turn.id)
                && let Some(mo) = g.mo.as_deref_mut()
            {
                mo.rotation = Some(rotation);
                mo.turning = true;
            }
            *template_notice = Some((
                "Drag to rotate orbitals · Shift-drag to roll · Double-click to reset".into(),
                true,
            ));
        } else if state.gesture.is_none()
            && self.tool.selects()
            && state.cursor.is_some_and(|p| bounds.contains(p))
            && (self.selected_model_view.is_some()
                || (!self.selected.is_empty()
                    && self
                        .doc
                        .models
                        .iter()
                        .any(|m| m.display == reshiki::models3d::Display::ThreeD)
                    && state
                        .scene
                        .borrow_mut()
                        .turn_model(self.doc, self.selected)
                        .and_then(|index| self.doc.models.get(index))
                        .is_some_and(|m| m.display == reshiki::models3d::Display::ThreeD)))
        {
            let hint = if self.selected_model_view.is_some() {
                "Drag edge to move · Drag corner to resize · Drag model to turn"
            } else {
                "Drag to rotate · Shift-drag to roll · Double-click to reset"
            };
            *template_notice = Some((hint.into(), true));
        }
        // A model turned by the drag or the tilt draws quickly until it is
        // let go.
        if let Cow::Owned(doc) = preview {
            for (model, before) in doc.models.iter_mut().zip(&self.doc.models) {
                model.turning |= model.rotation != before.rotation;
            }
        }
        if let Some((id, t)) = self.morph(iced::time::Instant::now())
            && let Some(model) = preview.to_mut().models.iter_mut().find(|m| m.contains(id))
        {
            model.morph = Some(t);
        }
    }

    pub(super) fn preview_pointer_edits(
        &self,
        draft: &mut Draft<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        if let Some(context) = self.equipment_authoring {
            if let Some(snap) = context.snap {
                draft.seat_hint = Some(super::SeatHint::new(self.doc, snap));
            }
            return;
        }
        let Draft {
            preview,
            ring_selection,
            smart,
            template_notice,
            ..
        } = draft;
        if let Some(p) = state.cursor {
            let end = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            if let (Some(Gesture::Graphic { start, hydrogens }), Tool::Graphic(kind)) =
                (&state.gesture, self.tool)
            {
                if kind == GraphicKind::Path {
                    if bounds.contains(p)
                        && let Some(stroke) = self.pen_stroke(*start, end)
                        && let Ok((doc, id, _)) = crate::canvas::pen::apply(
                            self.doc,
                            self.selected,
                            self.graphics.style,
                            stroke,
                        )
                    {
                        *preview = std::borrow::Cow::Owned(doc);
                        *ring_selection = Some(vec![id]);
                    }
                } else if matches!(kind, GraphicKind::Symbol(_) | GraphicKind::Orbital(_)) {
                    let drawing = self.scientific_drawing(kind, state.modifiers);
                    if matches!(kind, GraphicKind::Orbital(_)) {
                        let target = drawing.orbital_target(
                            self.doc,
                            *start,
                            self.camera.world_len(pick::PICK_RADIUS_PX),
                        );
                        *template_notice = Some((
                            target.map_or_else(
                                || "Orbital · Free node placement · Shift snaps angle".into(),
                                |id| {
                                    let label = self
                                        .doc
                                        .atom(id)
                                        .map_or("atom", |atom| atom.element.as_str());
                                    format!(
                                        "Orbital · Node snapped to {label} · {} frees",
                                        crate::platform::alt_key()
                                    )
                                },
                            ),
                            true,
                        ));
                    }
                    let mut hydrogens = hydrogens.borrow_mut();
                    if hydrogens.0 != self.graphics.revision {
                        *hydrogens = (self.graphics.revision, Default::default());
                    }
                    if let Ok(id) = drawing.place_with(
                        preview.to_mut(),
                        *start,
                        end,
                        self.graphic_constrain(kind, state.modifiers),
                        self.camera.world_len(pick::PICK_RADIUS_PX),
                        &hydrogens.1,
                    ) {
                        *ring_selection = Some(vec![id]);
                    }
                } else {
                    let id = preview.next_id();
                    let graphic = if kind == reshiki::graphics::GraphicKind::Table {
                        reshiki::graphics::table::editor::dragged(
                            id,
                            *start,
                            end,
                            self.graphics.table_grid,
                            self.doc.drawing_style.line_width_pt,
                        )
                        .ok()
                    } else {
                        Some(
                            crate::canvas::tlc::dragged(
                                id,
                                kind,
                                *start,
                                end,
                                self.graphics.style.clone(),
                                self.graphics.bracket_sides,
                                state.modifiers.shift() || self.graphics.constrain,
                            )
                            .with_arc(self.graphics.arc),
                        )
                    };
                    if let Some(mut graphic) = graphic {
                        if kind.brackets() {
                            graphic.superscript = self.graphics.superscript.map(str::to_owned);
                        }
                        preview.to_mut().graphics.push(graphic);
                        *ring_selection = Some(vec![id]);
                    }
                }
            }
            if let Some(Gesture::AtomMark { id, index, start }) = &state.gesture
                && start.distance(end) >= self.camera.world_len(pick::DRAG_SLOP_PX)
                && let Some(a) = preview.atom(*id)
                && let Some(mark) = a.marks.get(*index)
            {
                let free = state.modifiers.alt() || state.modifiers.shift();
                let placed = reshiki::scientific::orbit_mark(preview, a, mark, end, free);
                let degrees = (placed.offset.y.atan2(placed.offset.x).to_degrees().round() as i32)
                    .rem_euclid(360);
                let turn = if matches!(
                    placed.kind,
                    reshiki::scientific::MarkKind::LonePair
                        | reshiki::scientific::MarkKind::LonePairBar
                ) {
                    "dots tangent"
                } else {
                    "upright"
                };
                *template_notice = Some((
                    if free {
                        format!("Free · {degrees}° · {turn}")
                    } else {
                        format!(
                            "Orbit · {degrees}° · {turn} · {} or Shift frees",
                            crate::platform::alt_key()
                        )
                    },
                    true,
                ));
                if let Some(mark) = preview
                    .to_mut()
                    .atom_mut(*id)
                    .and_then(|a| a.marks.get_mut(*index))
                {
                    *mark = placed;
                }
            }
            if let Some(Gesture::ArrowHandle {
                id,
                index,
                free,
                grab,
            }) = &state.gesture
                && let Some(arrow) = self.doc.arrows.iter().find(|a| a.id == *id)
            {
                let end = end.offset(grab.x, grab.y);
                let end = if ArrowHandle::from_index(*index).is_some_and(ArrowHandle::is_endpoint) {
                    let (end, guides) = self.arrow_end(state, arrow, *index, end, bounds);
                    *smart = guides;
                    end
                } else {
                    end
                };
                if *free {
                    if let Some(a) = preview.to_mut().arrows.iter_mut().find(|a| a.id == *id) {
                        a.edit_handle_free(*index, end);
                    }
                } else {
                    reshiki::arrow_anchors::edit_handle(preview.to_mut(), *id, *index, end);
                }
            }
            if let Some(Gesture::Draw { start, .. }) = &state.gesture
                && self.tool == Tool::Arrow
                && start.distance(end) >= self.camera.world_len(pick::DRAG_SLOP_PX)
            {
                let end = arrow_endpoint(
                    *start,
                    end,
                    self.bond_drawing.fixed_angles && !state.modifiers.alt(),
                );
                let id = preview.next_id();
                let mut arrow = reshiki::document::Arrow::new(
                    id,
                    *start,
                    end,
                    self.arrows.preset,
                    self.arrows.style.clone(),
                );
                if let Some(sweep) = self.arrows.arc {
                    arrow.set_arc(sweep);
                }
                preview.to_mut().arrows.push(arrow);
            }
            if let Some(Gesture::AtomIndicator { owner }) = &state.gesture
                && let Some(anchor) = owner.anchor(preview)
            {
                owner.set_offset(
                    preview.to_mut(),
                    Some(World::new(end.x - anchor.x, end.y - anchor.y)),
                );
            }
            if let Some(Gesture::RepeatLabelMove { bracket, start }) = &state.gesture {
                reshiki::generic::move_repeat_label(
                    preview.to_mut(),
                    *bracket,
                    World::new(end.x - start.x, end.y - start.y),
                );
            }
            if let Some(Gesture::GraphicPoint { id, index }) = &state.gesture
                && let Some(g) = preview.to_mut().graphics.iter_mut().find(|g| g.id == *id)
            {
                let _ = g.edit_point(*index, end);
            }
            if let Some(Gesture::PathPoint(drag)) = &state.gesture
                && drag.dragged(end, self.camera)
                && let Some(g) = preview
                    .to_mut()
                    .graphics
                    .iter_mut()
                    .find(|g| g.id == drag.id)
            {
                if drag.free {
                    let _ = g.move_path_point_free(drag.index, drag.target(end));
                } else {
                    let _ = g.move_path_point(drag.index, drag.target(end));
                }
            }
        }
    }

    pub(super) fn preview_transform(
        &self,
        draft: &mut Draft<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        let Draft {
            preview,
            ring_selection,
            ..
        } = draft;
        if let (Some(Gesture::Transform(drag)), Some(p)) = (&state.gesture, state.cursor) {
            let end = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            drag.apply(preview.to_mut(), end, state.modifiers.shift());
            if drag.resizes_models() {
                // Follow the captions of the resized frames, as release does.
                let resized: Vec<_> = preview
                    .models
                    .iter()
                    .filter(|model| {
                        model.display != reshiki::models3d::Display::TwoD
                            && drag.ids.iter().any(|id| model.contains(*id))
                    })
                    .flat_map(|model| model.linked_ids(preview))
                    .collect();
                reshiki::molecule_names::preview_layout(preview.to_mut(), &resized);
            }
            if !preview.compound_numbers.is_empty() {
                reshiki::compound_numbers::preview_layout(preview.to_mut(), self.doc);
            }
            *ring_selection = Some(drag.ids.clone());
        }
    }

    /// A part or liquid handle dragged: the piece re-solved as release will
    /// leave it, with the value and any seat it lets go of beside the pointer.
    pub(super) fn preview_piece_handle(
        &self,
        draft: &mut Draft<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        use reshiki::equipment::solve::adjust;
        let (Some(Gesture::PieceHandle { id, handle, start }), Some(c)) =
            (&state.gesture, state.cursor)
        else {
            return;
        };
        let p = self
            .camera
            .world(Point::new(c.x - bounds.x, c.y - bounds.y), bounds);
        if handle.toggle || start.distance(p) < self.camera.world_len(pick::DRAG_SLOP_PX) {
            return;
        }
        if let Some(grip) = handle.grip.filter(|_| self.tool.selects()) {
            let reach = f64::from(self.camera.world_len(reshiki::equipment::solve::REACH_PX));
            let doc = draft.preview.to_mut();
            let to = [f64::from(p.x), f64::from(p.y)];
            if let Some(b) = reshiki::equipment::solve::hose::drag(doc, *id, grip, to, reach) {
                draft.seat_hint = Some(super::SeatHint {
                    at: World::new(b.point[0] as f32, b.point[1] as f32),
                    radius: (b.diameter() / 2.) as f32,
                    fits: true,
                    text: format!(
                        "Push onto the {}",
                        crate::app::equipment::joint_name(doc, &b.at)
                    ),
                });
            }
            return;
        }
        let Some(g) = self.doc.graphics.iter().find(|g| g.id == *id) else {
            return;
        };
        let Some(value) = adjust::dragged(g, handle, [f64::from(p.x), f64::from(p.y)]) else {
            return;
        };
        let text = crate::app::equipment::value_text(g, &handle.param, Some(&value));
        let result = match &handle.tube_end {
            Some(end) => adjust::snap_end(
                draft.preview.to_mut(),
                *id,
                &handle.param,
                end,
                value,
                self.camera.world_len(reshiki::equipment::solve::REACH_PX),
            ),
            None => {
                adjust::set(draft.preview.to_mut(), *id, &handle.param, value).map(|r| (r, None))
            }
        };
        if let Ok((mut released, snap)) = result {
            if handle.tube_end.is_some() {
                // Layout groups can reflow when the tube changes size. Show
                // the same final layout and seats that release will commit.
                if reshiki::transaction::reconcile_with_layout_anchor(
                    draft.preview.to_mut(),
                    self.doc.clone(),
                    *id,
                )
                .is_err()
                {
                    return;
                }
                released = self
                    .doc
                    .seats
                    .iter()
                    .filter(|s| !draft.preview.seats.contains(s))
                    .cloned()
                    .collect();
            }
            let note = crate::app::equipment::released_text(self.doc, *id, &released);
            draft.chain_badge = Some((p, text + &note, released.is_empty()));
            if let Some(snap) = snap {
                draft.seat_hint = Some(super::SeatHint::new(&draft.preview, &snap));
            }
        }
    }

    pub(super) fn preview_move(&self, draft: &mut Draft<'_>, state: &State, bounds: Rectangle) {
        let Draft {
            preview,
            ring_selection,
            translation,
            move_delta,
            smart,
            chain_badge,
            cycle_drop,
            seat_hint,
            ..
        } = draft;
        if let (Some(Gesture::StretchBond { start, plan }), Some(p)) =
            (&state.gesture, state.cursor)
        {
            let p = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            // The press-time plan measures the drag, as release does. The
            // branch moves with the plan resolved on the current drawing, as
            // the commit resolves it, so an Undo during the drag still agrees.
            let length = plan.dragged_length(World::new(p.x - start.x, p.y - start.y));
            let current = state
                .scene
                .borrow_mut()
                .stretch(self.doc, plan.fixed, plan.moving);
            if let Some(current) = current
                && let Ok(candidate) = current.translated(self.doc, length)
            {
                *preview = Cow::Owned(candidate);
                if !preview.compound_numbers.is_empty() {
                    reshiki::compound_numbers::preview_layout(preview.to_mut(), self.doc);
                }
                *ring_selection = Some(plan.ids.clone());
            }
            return;
        }
        if let (Some(Gesture::Move { start, ids, .. }), Some(p)) = (&state.gesture, state.cursor) {
            let p = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            let (delta, guides) =
                self.move_delta(state, ids, World::new(p.x - start.x, p.y - start.y), bounds);
            if start.distance(p) < self.camera.world_len(pick::CLICK_SLOP_PX) {
                *ring_selection = Some(ids.clone());
            } else if self.copies(state.modifiers) {
                let part = state.scene.borrow_mut().copy(self.doc, ids);
                *ring_selection = Some(reshiki::editing::append(preview.to_mut(), &part, delta));
                *smart = guides;
            } else if state.scene.borrow_mut().whole_document(self.doc, ids) {
                // Moving every object cannot change their relative geometry,
                // chemical labels, crossing gaps or ring attachment targets.
                preview.to_mut().translate(ids, delta.x, delta.y);
                *move_delta = Some(delta);
                reshiki::cycles::fit_moved(self.doc, preview.to_mut(), ids);
                *ring_selection = Some(ids.clone());
                // Fitted runs reproject ink and stations even on a rigid move;
                // render their actual candidate rather than shifting old curves.
                *translation = (!self
                    .doc
                    .graphics
                    .iter()
                    .any(|g| g.cycle.as_ref().is_some_and(|c| !c.split_runs.is_empty())))
                .then_some(delta);
            } else if let Some(snapped) =
                reshiki::editing::snap_ring(preview.to_mut(), ids, delta, 14.0 / self.camera.zoom)
            {
                // Fusing onto a ring wins over the guides, on release too.
                *ring_selection = Some(snapped);
            } else {
                preview.to_mut().translate(ids, delta.x, delta.y);
                *ring_selection = Some(ids.clone());
                let reach = self.camera.world_len(reshiki::equipment::solve::REACH_PX);
                // The snapped pose shows what releasing makes; guides would mislead.
                match reshiki::equipment::solve::snap(preview.to_mut(), ids, reach, false) {
                    Some(snap) => *seat_hint = Some(super::SeatHint::new(preview, &snap)),
                    None => {
                        *smart = guides;
                        if preview.seats.len() < self.doc.seats.len() {
                            *chain_badge = Some((p, "Release to take it off".into(), true));
                        } else {
                            *move_delta = Some(delta);
                        }
                    }
                }
                reshiki::cycles::fit_moved(self.doc, preview.to_mut(), ids);
                // The drawing shows what releasing here takes the piece out of.
                let left = preview.to_mut().take_out(ids, delta);
                if let Some(names) = reshiki::grouping::Container::names(&left) {
                    *move_delta = None;
                    *chain_badge = Some((p, format!("Release to take it out of {names}"), true));
                }
                // Show the complete candidate, including its refitted cycle.
                if let Some(proposal) = reshiki::cycles::propose_drop_from(self.doc, preview, ids) {
                    *preview = Cow::Owned(proposal.doc);
                    *move_delta = None;
                    *chain_badge = Some((p, proposal.target.tag.clone(), true));
                    *cycle_drop = Some(proposal.target);
                }
                // The tag sits below the dragged piece, clear of its bonds.
                if let Some((at, ..)) = chain_badge
                    && let Some((_, hi)) = cycle_drop
                        .as_ref()
                        .map(|t| t.ink)
                        .or_else(|| reshiki::scene::selection_bounds(preview, ids))
                {
                    at.y = at.y.max(hi.y);
                }
            }
            if !preview.compound_numbers.is_empty() {
                reshiki::compound_numbers::preview_layout(preview.to_mut(), self.doc);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn region_preview(&self, state: &State, bounds: Rectangle) -> Option<Vec<u64>> {
        let mut draft = Draft::new(self.doc);
        self.preview_region(&mut draft, state, bounds);
        draft.ring_selection
    }

    pub(super) fn preview_region(&self, draft: &mut Draft<'_>, state: &State, bounds: Rectangle) {
        let Draft { ring_selection, .. } = draft;
        if let Some(p) = state.cursor {
            let end = self
                .camera
                .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
            let polygon = match &state.gesture {
                Some(Gesture::Select { start }) => Some(vec![
                    *start,
                    World::new(end.x, start.y),
                    end,
                    World::new(start.x, end.y),
                ]),
                Some(Gesture::Lasso { points }) => {
                    let mut p = points.clone();
                    p.push(end);
                    Some(p)
                }
                _ => None,
            };
            if let Some(polygon) = polygon {
                *ring_selection = Some(region_selection(
                    self.doc,
                    self.drawing_selected(),
                    &polygon,
                    state.modifiers,
                ));
            }
        }
    }
}

#[cfg(test)]
mod cycle_drop_tests;
#[cfg(test)]
mod stretch_tests;
