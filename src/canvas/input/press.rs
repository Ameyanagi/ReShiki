//! Mouse presses on the paper: the context menu and the gesture a left press starts.

use crate::canvas::hit::{
    SelectionHit, SelectionTarget, bond_text_at, cell_filter, indicator_allowed, nearest_atom,
    nearest_bond, ring_at, selection_hit, selection_hit_cached,
};
use crate::canvas::pick::{HANDLE_PICK_PX, PICK_RADIUS_PX};
use crate::canvas::{
    Edit, Gesture, HandleClick, MoleculeCanvas, State, Tool, TransformDrag, World, cache, tilt,
};
use iced::widget::canvas::Action;
use iced::{Point, Rectangle};
use reshiki::{chains::ChainMode, graphics::GraphicKind};

impl MoleculeCanvas<'_> {
    fn profile_animation_gesture(&self, action: Action<Edit>) -> Action<Edit> {
        if self.graphics.profile_animation.is_some() {
            Action::publish(Edit::PauseProfileAnimation).and_capture()
        } else {
            action
        }
    }

    fn press_hit(&self, state: &State, p: World) -> SelectionHit {
        let reach = self.camera.world_len(PICK_RADIUS_PX);
        if self.doc.models.is_empty() {
            return selection_hit(self.doc, p, reach);
        }
        let _frame = cache::Frame::begin(&state.scene, self.doc);
        selection_hit_cached(self.doc, p, reach, &mut state.scene.borrow_mut())
    }

    pub(super) fn right_press(
        &self,
        state: &mut State,
        point: Option<Point>,
        bounds: Rectangle,
        canvas_bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        if self.equipment_authoring.is_some() {
            state.end_gesture();
            return Some(Action::request_redraw().and_capture());
        }
        let point = point?;
        let p = self.camera.world(point, bounds);
        // A right-click while an eyedropper is armed cancels the pick
        // instead of opening the context menu.
        if self.color_pick {
            state.end_gesture();
            state.last_click = None;
            return Some(Action::publish(Edit::StopColorPick).and_capture());
        }
        let mut hit = self.press_hit(state, p).ids;
        if hit.is_empty() {
            hit = ring_at(self.doc, p).unwrap_or_default();
        }
        let target = hit.clone();
        hit = self.doc.expand_groups(&hit);
        let inside_selection = hit.is_empty()
            && if self.selected_model_view.is_some() {
                self.selection_box(state, bounds).is_some_and(|selection| {
                    selection.contains(point)
                        || selection.edge_hit(point, super::super::models3d::EDGE_PX)
                })
            } else {
                let line = reshiki::scene::ring_line_atoms(self.doc, self.selected);
                reshiki::scene::drawing_selection_bounds(
                    self.doc,
                    line.as_deref().unwrap_or(self.selected),
                    None,
                )
                .is_some_and(|(lo, hi)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y)
            };
        // A part picked out of its group keeps that selection too.
        let selected = if inside_selection
            || (!hit.is_empty() && hit.iter().all(|id| self.drawing_selected().contains(id)))
            || (!target.is_empty() && target.iter().all(|id| self.drawing_selected().contains(id)))
        {
            self.selected.to_vec()
        } else {
            hit
        };
        state.end_gesture();
        state.last_click = None;
        let position =
            point + iced::Vector::new(bounds.x - canvas_bounds.x, bounds.y - canvas_bounds.y);
        Some(
            Action::publish(Edit::ContextMenu {
                position,
                at: p,
                selected,
                hit: target,
            })
            .and_capture(),
        )
    }

    pub(super) fn left_press(
        &self,
        state: &mut State,
        point: Option<Point>,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        // Only another press on a transform handle can complete the pair.
        let last_transform_click = state.last_transform_click.take();
        state.pull_out = false;
        let point = point?;
        if matches!(
            state.gesture,
            Some(Gesture::Move { .. } | Gesture::MoveModelView { .. })
        ) {
            state.end_gesture();
            state.shift_click = None;
        }
        let p = self.camera.world(point, bounds);
        // An armed eyedropper samples instead of editing: no gesture starts
        // and nothing is placed while the pick waits for this click.
        if self.color_pick {
            state.end_gesture();
            state.last_click = None;
            return Some(
                Action::publish(Edit::SampleColor(p, self.camera.world_len(PICK_RADIUS_PX)))
                    .and_capture(),
            );
        }
        if let Some(context) = self.equipment_authoring {
            state.end_gesture();
            state.last_click = None;
            return Some(if context.measuring {
                Action::publish(Edit::EquipmentAuthoringPoint(p)).and_capture()
            } else if context.trial.is_none() {
                Action::publish(Edit::EquipmentAuthoringShape {
                    at: p,
                    reach: self.camera.world_len(PICK_RADIUS_PX),
                })
                .and_capture()
            } else {
                Action::request_redraw().and_capture()
            });
        }
        if self.tool == Tool::MsScissors {
            state.last_click = None;
            state
                .scissors
                .start(p, self.camera, state.modifiers.shift());
            return Some(Action::request_redraw().and_capture());
        }
        if self.tool == Tool::Erase {
            state.gesture = Some(Gesture::Erase { last: p });
            return Some(Action::publish(Edit::EraseStart(p)).and_capture());
        }
        if self.tool == Tool::Equipment {
            if self.piece.is_some_and(|d| d.tube.is_some()) {
                state.gesture = Some(Gesture::Hose { start: p });
                return Some(Action::request_redraw().and_capture());
            }
            return Some(Action::publish(Edit::Piece(p)).and_capture());
        }
        if self.tool == Tool::Icons {
            return Some(Action::publish(Edit::Icon(p)).and_capture());
        }
        if self.tool == Tool::Tilt {
            return self
                .press_turn(state, p, point)
                .or_else(|| self.press_tilt(state, p, point));
        }
        if let Tool::StretchBond { fixed, moving } = self.tool {
            return self.press_stretch(state, p, fixed, moving);
        }
        if let Some(action) = self.press_arrow_handle(state, p) {
            return Some(action);
        }
        if let Some(action) = self.press_piece_handle(state, p) {
            return Some(action);
        }
        if let Some(action) = self.press_edit_points(state, p) {
            return Some(action);
        }
        if let Some(action) = self.press_path_animation(state, p, point, bounds) {
            state.last_transform_click = None;
            return Some(action);
        }
        if let Some(action) = self.press_mo_picture(state, p, point) {
            state.last_transform_click = None;
            return Some(action);
        }
        if let Some(action) =
            self.press_transform_handle(state, p, point, bounds, last_transform_click)
        {
            return Some(action);
        }
        if let Some(id) = self.model_view_move_target(state, p, bounds) {
            state.last_click = None;
            state.gesture = Some(Gesture::MoveModelView { id, start: p });
            return Some(Action::publish(Edit::Hover(None)).and_capture());
        }
        let model_frame = self.model_frame_hit(state, p, bounds);
        if model_frame.is_none()
            && let Some(action) = self.press_turn(state, p, point)
        {
            return Some(action);
        }
        self.start_gesture(state, p, point, bounds, model_frame)
    }

    fn press_tilt(&self, state: &mut State, p: World, point: Point) -> Option<Action<Edit>> {
        let selected = self.drawing_selected();
        let line = reshiki::scene::ring_line_atoms(self.doc, selected);
        let framed = line.as_deref().unwrap_or(selected);
        let mut hit = self.press_hit(state, p).ids;
        if hit.is_empty() {
            hit = ring_at(self.doc, p).unwrap_or_default();
        }
        let in_selection = reshiki::scene::drawing_selection_bounds(self.doc, framed, None)
            .is_some_and(|(lo, hi)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y);
        let ids = if tilt::available(self.doc, framed)
            && ((hit.is_empty() && in_selection)
                || (!hit.is_empty() && hit.iter().all(|id| framed.contains(id))))
        {
            framed.to_vec()
        } else {
            let mut ids = self.doc.expand_groups(&hit);
            if !tilt::available(self.doc, &ids) {
                ids = reshiki::editing::groups(self.doc, &self.doc.all_ids())
                    .into_iter()
                    .filter(|g| {
                        g.iter()
                            .any(|id| hit.contains(id) && self.doc.atom(*id).is_some())
                    })
                    .flatten()
                    .collect();
            }
            ids
        };
        let ids = reshiki::scene::ring_line_atoms(self.doc, &ids).unwrap_or(ids);
        state.last_click = None;
        state.gesture = Some(if tilt::available(self.doc, &ids) {
            Gesture::Tilt(tilt::TiltDrag { ids, start: point })
        } else {
            Gesture::Select { start: p }
        });
        Some(self.profile_animation_gesture(Action::publish(Edit::Hover(None)).and_capture()))
    }

    fn press_stretch(
        &self,
        state: &mut State,
        p: World,
        fixed: u64,
        moving: u64,
    ) -> Option<Action<Edit>> {
        if let Some(plan) = state.scene.get_mut().stretch(self.doc, fixed, moving) {
            let hit = self.press_hit(state, p).ids;
            if hit.iter().any(|id| plan.ids.contains(id)) {
                state.gesture = Some(Gesture::StretchBond {
                    start: p,
                    plan: (*plan).clone(),
                });
                return Some(Action::publish(Edit::Hover(None)).and_capture());
            }
        }
        Some(Action::request_redraw().and_capture())
    }

    /// A selected piece's part or liquid handle; Option-drag still pulls a
    /// piece out of its assembly.
    fn press_piece_handle(&self, state: &mut State, p: World) -> Option<Action<Edit>> {
        if !self.tool.selects() || state.modifiers.alt() {
            return None;
        }
        let (id, handle) = self.piece_handle_at(p)?;
        state.gesture = Some(Gesture::PieceHandle {
            id,
            handle,
            start: p,
        });
        Some(Action::request_redraw().and_capture())
    }

    /// The handle of a selected piece nearest `p`, within pick reach.
    pub(in crate::canvas) fn piece_handle_at(
        &self,
        p: World,
    ) -> Option<(u64, reshiki::equipment::solve::adjust::Handle)> {
        let q = [f64::from(p.x), f64::from(p.y)];
        let reach = f64::from(self.camera.world_len(HANDLE_PICK_PX));
        let allowed = cell_filter(self.doc, p);
        (self.doc.graphics.iter())
            .filter(|g| g.piece.is_some() && self.selected.contains(&g.id))
            .flat_map(|g| {
                reshiki::equipment::solve::adjust::handles(g)
                    .into_iter()
                    .map(move |h| (g.id, h))
            })
            .map(|(id, h)| ((h.at[0] - q[0]).hypot(h.at[1] - q[1]), id, h))
            .filter(|(d, id, _)| *d <= reach && allowed(*id))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id, h)| (id, h))
    }

    fn press_arrow_handle(&self, state: &mut State, p: World) -> Option<Action<Edit>> {
        let allowed = cell_filter(self.doc, p);
        if (self.tool.selects() || matches!(self.tool, Tool::Arrow | Tool::EditPoints))
            && self.selected.len() == 1
        {
            for a in self.doc.arrows.iter().filter(|a| {
                self.selected.contains(&a.id) && self.doc.atom_visible(a.id) && allowed(a.id)
            }) {
                if let Some(index) = a.handle_at(p, self.camera.world_len(HANDLE_PICK_PX)) {
                    let node = reshiki::arrows::node_handle(index);
                    let grab = node
                        .and_then(|_| a.handle_point(index))
                        .map_or(World::default(), |h| World::new(h.x - p.x, h.y - p.y));
                    state.gesture = Some(Gesture::ArrowHandle {
                        id: a.id,
                        index,
                        free: node.is_some_and(|(_, part)| part != reshiki::arrows::NodePart::Node)
                            && state.modifiers.alt(),
                        grab,
                    });
                    return Some(Action::request_redraw().and_capture());
                }
                // In Edit points, a click on the selected arrow's shaft adds a node.
                if self.tool == Tool::EditPoints
                    && a.kind != "bent"
                    && a.nearest_shaft_point(p).2 < self.camera.world_len(PICK_RADIUS_PX)
                {
                    return Some(Action::publish(Edit::ArrowNodeInsert(a.id, p)).and_capture());
                }
            }
        }
        None
    }

    fn press_edit_points(&self, state: &mut State, p: World) -> Option<Action<Edit>> {
        let allowed = cell_filter(self.doc, p);
        if self.tool == Tool::EditPoints {
            if let Some(indicator) =
                reshiki::atom_labels::indicators(self.doc)
                    .into_iter()
                    .find(|i| {
                        i.owner.selected(self.selected)
                            && i.owner.drawn(self.doc)
                            && i.center.distance(p) < 9. / self.camera.zoom
                            && indicator_allowed(i.owner, &allowed)
                    })
            {
                state.gesture = Some(Gesture::AtomIndicator {
                    owner: indicator.owner,
                });
                return Some(Action::request_redraw().and_capture());
            }
            for a in self.doc.atoms.iter().filter(|a| {
                self.selected.contains(&a.id) && self.doc.atom_drawn(a.id) && allowed(a.id)
            }) {
                if let Some(index) = a.marks.iter().position(|m| {
                    reshiki::scientific::mark_drawn(self.doc, a, m)
                        && a.position.offset(m.offset.x, m.offset.y).distance(p)
                            < self.camera.world_len(HANDLE_PICK_PX)
                }) {
                    state.gesture = Some(Gesture::AtomMark {
                        id: a.id,
                        index,
                        start: p,
                    });
                    return Some(Action::request_redraw().and_capture());
                }
            }
        }
        if self.tool == Tool::EditPoints {
            if let Some(id) = nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX))
                .filter(|id| {
                    self.doc.atom(*id).is_some_and(|a| a.attachment.is_some())
                        && self.doc.abbreviation(*id).is_none()
                })
            {
                state.gesture = Some(Gesture::Move {
                    start: p,
                    ids: vec![id],
                    clicked: vec![id],
                });
                return Some(Action::request_redraw().and_capture());
            }
            for g in self
                .doc
                .graphics
                .iter()
                // A panel keeps its shape; its frame handles resize it. A
                // cycle's shape comes from its parts; a piece's from its definition.
                .filter(|g| {
                    self.selected.contains(&g.id)
                        && g.panel.is_none()
                        && g.cycle.is_none()
                        && g.kind != reshiki::graphics::GraphicKind::Piece
                        && !g.is_icon()
                        && allowed(g.id)
                })
            {
                if let Some(handles) = g.path_handles() {
                    if let Some(handle) = handles
                        .into_iter()
                        .filter(|h| h.point.distance(p) < self.camera.world_len(HANDLE_PICK_PX))
                        .min_by(|a, b| a.point.distance(p).total_cmp(&b.point.distance(p)))
                    {
                        state.gesture = Some(Gesture::PathPoint(crate::canvas::pen::PointDrag {
                            id: g.id,
                            index: handle.index,
                            node: handle.node,
                            free: !handle.node && state.modifiers.alt(),
                            pressed: p,
                            original: handle.point,
                        }));
                        return Some(Action::request_redraw().and_capture());
                    }
                    continue;
                }
                let points = g.edit_points();
                let hit = |q: &World| q.distance(p) < self.camera.world_len(HANDLE_PICK_PX);
                let index = if g.kind == GraphicKind::Arc {
                    // Coincident full-circle endpoints must expose the end.
                    points.iter().rposition(hit)
                } else {
                    points.iter().position(hit)
                };
                if let Some(index) = index {
                    state.gesture = Some(Gesture::GraphicPoint { id: g.id, index });
                    return Some(Action::request_redraw().and_capture());
                }
            }
            // After the bracket's own points, which win where they overlap.
            let pad = self.camera.world_len(3.);
            if let Some(bracket) = self
                .doc
                .generic
                .repeats
                .iter()
                .filter(|u| self.selected.iter().any(|id| u.drawn_with(*id)))
                .find_map(|u| {
                    let (lo, hi) = u.label_box(self.doc)?;
                    let inside = (lo.x - pad..=hi.x + pad).contains(&p.x)
                        && (lo.y - pad..=hi.y + pad).contains(&p.y);
                    let bracket = u.bracket?;
                    (inside && allowed(bracket)).then_some(bracket)
                })
            {
                state.gesture = Some(Gesture::RepeatLabelMove { bracket, start: p });
                return Some(Action::request_redraw().and_capture());
            }
        }
        None
    }

    fn press_transform_handle(
        &self,
        state: &mut State,
        p: World,
        point: Point,
        bounds: Rectangle,
        last_transform_click: Option<HandleClick>,
    ) -> Option<Action<Edit>> {
        if self.tool.selects()
            && !self.reviewing_pair
            && let Some(selection) = self.selection_box(state, bounds)
            && let Some(handle) = selection.hit(point)
        {
            state.last_click = None;
            state.last_transform_click = last_transform_click;
            state.gesture = Some(Gesture::Transform(Box::new(TransformDrag::new(
                selection,
                handle,
                p,
                self.selected,
            ))));
            return Some(self.profile_animation_gesture(Action::request_redraw().and_capture()));
        }
        None
    }

    fn start_gesture(
        &self,
        state: &mut State,
        p: World,
        point: Point,
        bounds: Rectangle,
        model_frame: Option<Vec<u64>>,
    ) -> Option<Action<Edit>> {
        let selected = self.drawing_selected();
        let (mut hit, mut target) = if let Some(atoms) = model_frame {
            (atoms, None)
        } else {
            let hit = self.press_hit(state, p);
            let target = hit.drawing_target();
            (hit.ids, target)
        };
        // Empty space in a spectrum is a click target. A region drag
        // can start there until the entire figure is selected.
        let spectrum = target.and_then(|target| match target {
            SelectionTarget::Spectrum { group, .. } => {
                self.doc.groups.iter().find(|g| g.id == group)
            }
            _ => None,
        });
        if self.tool.selects()
            && let Some(group) = spectrum
            && !group.members.iter().all(|id| selected.contains(id))
        {
            state.selection_press =
                target.map(|target| (target, Point::new(bounds.x + point.x, bounds.y + point.y)));
            state.gesture = Some(if self.tool == Tool::Lasso {
                Gesture::Lasso { points: vec![p] }
            } else {
                Gesture::Select { start: p }
            });
            state.last_click = None;
            return Some(self.profile_animation_gesture(Action::request_redraw().and_capture()));
        }
        if self.tool.selects()
            && hit.is_empty()
            && let Some(ring) = ring_at(self.doc, p)
        {
            target = ring.first().copied().map(SelectionTarget::Ring);
            hit = ring;
        }
        // An empty spot inside the drawn box can grab the selection. Keep
        // Shift and Alt available for toggling or subtracting selection regions.
        let grab_selection = hit.is_empty()
            && self.tool.selects()
            && !self.reviewing_pair
            && !selected.is_empty()
            && !state.modifiers.alt()
            && (!state.modifiers.shift() || self.copies(state.modifiers))
            && !selected
                .iter()
                .any(|id| reshiki::models3d::hides(self.doc, *id))
            && state
                .scene
                .get_mut()
                .selection(self.doc, selected, self.camera, bounds)
                .is_some_and(|selection| selection.contains(self.camera.screen(p, bounds)));
        // Text in a shape drags its shape, and the shape's group.
        hit = reshiki::shape_text::with_holders(self.doc, &hit);
        // What was clicked before groups widen it: a part picked out of its
        // group with Option/Alt drags on its own.
        let picked = hit.clone();
        if self.tool.selects() {
            hit = if state.modifiers.alt() {
                // A cycle part is picked whole: its molecule or its text.
                reshiki::cycles::whole_parts(self.doc, &self.doc.expand_integral_groups(&hit))
            } else {
                self.doc.expand_groups(&hit)
            };
        }
        let text = self
            .tool
            .bonds_from_text()
            .then(|| bond_text_at(self.doc, p, self.camera.world_len(PICK_RADIUS_PX)))
            .flatten();
        if let Some(error) = text.and_then(|id| reshiki::atom_text::text_atom_refusal(self.doc, id))
        {
            state.gesture = None;
            return Some(Action::publish(Edit::TextBondRefused(error)).and_capture());
        }
        let text_start = text.and_then(|id| reshiki::atom_text::text_atom_position(self.doc, id));
        state.gesture = match self.tool {
            Tool::Chain(mode) => {
                let source = nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX));
                let start = source
                    .and_then(|id| self.doc.atom(id).map(|a| a.position))
                    .or(text_start)
                    .unwrap_or(p);
                Some(Gesture::Chain {
                    start,
                    pressed: p,
                    source,
                    source_text: text,
                    points: vec![start],
                    snaking: mode == ChainMode::Snaking,
                    dragged: false,
                })
            }
            Tool::Graphic(_) => Some(Gesture::Graphic {
                start: p,
                hydrogens: Default::default(),
            }),
            Tool::EditPoints => {
                return Some(Action::publish(Edit::Select(hit)).and_capture());
            }
            Tool::Select | Tool::Lasso => Some(if grab_selection || !hit.is_empty() {
                state.selection_press = target
                    .map(|target| (target, Point::new(bounds.x + point.x, bounds.y + point.y)));
                // A click picks the whole object first, then the piece
                // under the pointer inside it.
                let clicked = if let Some(group) = spectrum {
                    group.members.clone()
                } else if state.modifiers.shift() || state.modifiers.alt() {
                    hit.clone()
                } else {
                    self.doc.click_selection(selected, &picked)
                };
                let ids = reshiki::attachments::movement_selection(
                    self.doc,
                    &if grab_selection {
                        selected.to_vec()
                    } else if state.modifiers.shift() {
                        reshiki::selection_region::combine(selected, &hit, true, false)
                    } else if !state.modifiers.alt()
                        && !picked.is_empty()
                        && picked.iter().all(|id| selected.contains(id))
                    {
                        selected.to_vec()
                    } else {
                        clicked.clone()
                    },
                );
                // A fresh or individually selected tube/bore drag slides
                // at its through attachment. Click-expanded assemblies
                // differ from a whole assembly selected before the press.
                let sliding = (!state.modifiers.alt()
                    && !state.modifiers.shift()
                    && !self.copies(state.modifiers))
                .then(|| {
                    reshiki::equipment::solve::carried_through(self.doc, &ids, &picked, selected)
                })
                .flatten();
                // Other drags carry the assembly or slide along a stand.
                // A picked-out piece, or Alt, otherwise pulls it out.
                let piece = self.doc.expand_groups(&ids).len()
                    > ids.iter().collect::<std::collections::HashSet<_>>().len();
                state.pull_out = state.modifiers.alt() || (piece && sliding.is_none());
                let ids = if let Some(ids) = sliding {
                    ids
                } else if state.pull_out {
                    reshiki::equipment::solve::detached(self.doc, &ids)
                } else {
                    reshiki::equipment::solve::carried(self.doc, &ids, &picked)
                };
                Gesture::Move {
                    start: p,
                    ids,
                    clicked,
                }
            } else if self.tool == Tool::Lasso {
                Gesture::Lasso { points: vec![p] }
            } else {
                Gesture::Select { start: p }
            }),
            Tool::Atom
                if nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX)).is_some() =>
            {
                Some(Gesture::Draw {
                    start: p,
                    pressed: p,
                    id: nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX)),
                    text: None,
                })
            }
            Tool::Bond(_)
            | Tool::StyledBond(_)
            | Tool::Wedge
            | Tool::Hash
            | Tool::Wavy
            | Tool::Arrow => Some(Gesture::Draw {
                start: text_start.unwrap_or(p),
                pressed: p,
                text,
                id: if self.tool == Tool::Arrow {
                    None
                } else {
                    nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX))
                },
            }),
            Tool::Ring | Tool::RingPreset(_) | Tool::Template => Some(Gesture::Ring {
                start: p,
                attached: nearest_atom(self.doc, p, self.camera.world_len(PICK_RADIUS_PX))
                    .is_some()
                    || nearest_bond(self.doc, p, self.camera.world_len(PICK_RADIUS_PX)).is_some(),
            }),
            // Option/Alt-click repeats the last label, as in ChemDraw. The app
            // detects double-clicks: opening the label editor rebuilds the view.
            Tool::Text if state.modifiers.alt() => {
                return Some(Action::publish(Edit::RepeatLabel(p)).and_capture());
            }
            _ => return Some(Action::publish(Edit::Click(p)).and_capture()),
        };
        if let Some(Gesture::Move { ids, .. }) = &state.gesture
            && !self.copies(state.modifiers)
        {
            let _frame = cache::Frame::begin(&state.scene, self.doc);
            let mut cache = state.scene.borrow_mut();
            if cache.translation(self.doc, ids).is_some() {
                cache.selection(self.doc, ids, self.camera, bounds);
            }
        }
        Some(self.profile_animation_gesture(Action::publish(Edit::Hover(None)).and_capture()))
    }
}

#[cfg(test)]
mod tilt_tests {
    use super::*;
    use crate::canvas::tests::chain_canvas;
    use reshiki::document::Document;

    #[test]
    fn press_tilt_expands_cp_centre_line_before_creating_tilt_drag() {
        let mut doc = Document::default();
        let (fe, ring) = crate::canvas::add_cp_ring(&mut doc, World::default());
        let line = [ring[0], fe];
        let expected = reshiki::scene::ring_line_atoms(&doc, &line).unwrap();

        for selected in [&line[..], &[]] {
            let mut canvas = chain_canvas(&doc, ChainMode::Straight);
            canvas.tool = Tool::Tilt;
            canvas.selected = selected;
            let mut state = State::default();
            let _ = canvas.press_tilt(&mut state, World::new(0., 85.), Point::new(200., 200.));
            let Some(Gesture::Tilt(drag)) = state.gesture else {
                panic!("expected TiltDrag for selection {selected:?}");
            };
            assert_eq!(drag.ids, expected);
        }

        // Pressing blank space inside the full ring box (left of ring[0]/Fe)
        // or another carbon of the same ring still tilts the whole ring + metal.
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Tilt;
        canvas.selected = &line;
        for at in [World::new(-30., 70.), doc.atom(ring[2]).unwrap().position] {
            let mut state = State::default();
            let _ = canvas.press_tilt(&mut state, at, Point::new(200., 200.));
            let Some(Gesture::Tilt(drag)) = state.gesture else {
                panic!("expected TiltDrag at {at:?}");
            };
            assert_eq!(drag.ids, expected);
        }
    }
}
