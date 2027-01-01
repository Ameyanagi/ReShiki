//! Pointer releases: finish the active gesture as one edit.

use crate::canvas::hit::{
    BondTarget, SelectionTarget, hit_object, region_selection, selected_bond_at,
};
use crate::canvas::pick::{CLICK_SLOP_PX, DRAG_SLOP_PX, HANDLE_PICK_PX, PICK_RADIUS_PX};
use crate::canvas::snapping::arrow_endpoint;
use crate::canvas::{
    DOUBLE_CLICK_INTERVAL, Edit, Gesture, HandleClick, MoleculeCanvas, SelectionReveal, ShiftClick,
    State, Tool, TransformDrag, World, delocalized_ring_size, tilt,
};
use iced::widget::canvas::Action;
use iced::{Point, Rectangle};
use reshiki::arrows::ArrowHandle;
use reshiki::graphics::GraphicKind;
use std::ops::ControlFlow;

const DOUBLE_CLICK_SLOP_PX: f32 = 4.;

// A click acts on one target. Complete a partial target or remove a complete one.
fn toggle_click(selected: &[u64], target: &[u64]) -> Vec<u64> {
    let remove = target.iter().all(|id| selected.contains(id));
    reshiki::selection_region::combine(selected, target, true, remove)
}

impl MoleculeCanvas<'_> {
    pub(super) fn button_released(
        &self,
        state: &mut State,
        point: Option<Point>,
        bounds: Rectangle,
        inside: bool,
    ) -> Option<Action<Edit>> {
        let gesture = state.end_gesture()?;
        // An unselected spectrum interior starts a region until release. A
        // click there and a click on the selected figure form the same pair.
        if let (Some((target @ SelectionTarget::Spectrum { curve, .. }, start)), Some(end)) =
            (state.selection_press, point)
            && inside
            && matches!(gesture, Gesture::Select { .. } | Gesture::Lasso { .. })
            && start.distance(Point::new(bounds.x + end.x, bounds.y + end.y)) < CLICK_SLOP_PX
        {
            state.selection_press = None;
            let ids = self.doc.expand_groups(&[curve]);
            let selection = if state.modifiers.shift() && !state.modifiers.alt() {
                match self.release_shift_click(state, target, start, &ids) {
                    ControlFlow::Continue(selected) => selected,
                    ControlFlow::Break(action) => return Some(action),
                }
            } else {
                state.shift_click = None;
                reshiki::selection_region::combine(
                    self.drawing_selected(),
                    &ids,
                    false,
                    state.modifiers.alt(),
                )
            };
            let edit = self.pointer_selection(selection, self.camera.world(end, bounds));
            return Some(Action::publish(edit).and_capture());
        }
        if !matches!(gesture, Gesture::Move { .. }) || point.is_none() {
            state.selection_press = None;
            state.shift_click = None;
        }
        if matches!(gesture, Gesture::Erase { .. }) {
            return Some(Action::publish(Edit::EraseEnd).and_capture());
        }
        let position = point?;
        let p = self.camera.world(position, bounds);
        let edit = match gesture {
            Gesture::Chain {
                start,
                pressed,
                source,
                source_text,
                points,
                snaking,
                dragged,
            } => {
                if !inside {
                    return Some(Action::request_redraw().and_capture());
                }
                let (points, target) = self.chain_plan(
                    (start, pressed),
                    (source, source_text),
                    &points,
                    (snaking, dragged, false),
                    p,
                    state.modifiers,
                );
                if dragged && points.len() < 2 {
                    return Some(Action::request_redraw().and_capture());
                }
                Edit::Chain {
                    points,
                    source,
                    source_text,
                    target,
                }
            }
            Gesture::Graphic { start, .. } => match self.release_graphic(state, start, p, inside) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::ArrowHandle {
                id,
                index,
                free,
                grab,
            } => {
                let p = p.offset(grab.x, grab.y);
                match self.release_arrow_handle(state, id, index, p, bounds, inside) {
                    ControlFlow::Continue(Edit::ArrowHandle(id, index, p)) if free => {
                        Edit::ArrowControlFree(id, index, p)
                    }
                    ControlFlow::Continue(edit) => edit,
                    ControlFlow::Break(action) => return Some(action),
                }
            }
            Gesture::AtomMark { id, index, start } => {
                // A click on the handle leaves the mark where it was.
                if !inside || start.distance(p) < self.camera.world_len(DRAG_SLOP_PX) {
                    return Some(Action::request_redraw().and_capture());
                }
                Edit::AtomMark(
                    id,
                    index,
                    p,
                    state.modifiers.alt() || state.modifiers.shift(),
                )
            }
            Gesture::AtomIndicator { owner } => Edit::AtomIndicator(owner, p),
            Gesture::RepeatLabelMove { bracket, start } => {
                // A click on the label leaves it where it was.
                if !inside || start.distance(p) < self.camera.world_len(DRAG_SLOP_PX) {
                    return Some(Action::request_redraw().and_capture());
                }
                Edit::RepeatLabelMove(bracket, World::new(p.x - start.x, p.y - start.y))
            }
            Gesture::Hose { start } => {
                if !inside {
                    return Some(Action::request_redraw().and_capture());
                }
                let clicked = start.distance(p) < self.camera.world_len(DRAG_SLOP_PX);
                Edit::Hose(start, if clicked { start } else { p })
            }
            Gesture::PieceHandle {
                id,
                handle:
                    reshiki::equipment::solve::adjust::Handle {
                        grip: Some(grip), ..
                    },
                start,
            } => {
                if !inside
                    || !self.tool.selects()
                    || start.distance(p) < self.camera.world_len(DRAG_SLOP_PX)
                {
                    return Some(Action::request_redraw().and_capture());
                }
                Edit::HoseGrip { id, grip, to: p }
            }
            Gesture::PieceHandle { id, handle, start } => {
                use reshiki::equipment::solve::adjust;
                let g = self.doc.graphics.iter().find(|g| g.id == id)?;
                // A click switches a state; a drag sets a value.
                let clicked = start.distance(p) < self.camera.world_len(DRAG_SLOP_PX);
                let value = match (clicked, handle.toggle) {
                    (true, true) => adjust::toggled(g, &handle.param),
                    (false, false) => adjust::dragged(g, &handle, [f64::from(p.x), f64::from(p.y)]),
                    _ => None,
                };
                let Some(value) = value.filter(|_| inside && self.tool.selects()) else {
                    return Some(Action::request_redraw().and_capture());
                };
                if let Some(end) = handle.tube_end {
                    Edit::TubeEnd {
                        id,
                        param: handle.param,
                        end,
                        value,
                    }
                } else {
                    Edit::PieceParam {
                        id,
                        param: handle.param,
                        value,
                    }
                }
            }
            Gesture::GraphicPoint { id, index } => Edit::GraphicPoint(id, index, p),
            Gesture::PathPoint(drag) => {
                if !drag.dragged(p, self.camera) {
                    if drag.node {
                        Edit::PathNodeClick(drag.id, drag.index)
                    } else {
                        Edit::GraphicPoint(drag.id, drag.index, drag.original)
                    }
                } else {
                    Edit::PathPoint {
                        id: drag.id,
                        index: drag.index,
                        point: drag.target(p),
                        free: drag.free,
                    }
                }
            }
            Gesture::Transform(drag) => {
                match self.release_transform(state, *drag, p, position, inside) {
                    ControlFlow::Continue(edit) => edit,
                    ControlFlow::Break(action) => return Some(action),
                }
            }
            Gesture::TurnPath(turn) => {
                match self.release_path_turn(state, turn, position, bounds) {
                    ControlFlow::Continue(edit) => edit,
                    ControlFlow::Break(action) => return Some(action),
                }
            }
            Gesture::TurnMo(turn) => match self.release_mo_turn(state, turn, position, bounds) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::ScrubPath { .. } => return Some(Action::request_redraw().and_capture()),
            Gesture::Turn(turn) => match self.release_turn(state, turn, position, bounds) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::MoveModelView { id, start } => {
                if start.distance(p) < self.camera.world_len(CLICK_SLOP_PX) {
                    Edit::SelectModelView(id)
                } else {
                    Edit::MoveModelView(
                        id,
                        super::super::models3d::model_move_delta(start, p, state.modifiers.shift()),
                    )
                }
            }
            Gesture::Tilt(drag) => match self.release_tilt(state, drag, position, inside) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::Ring { start, attached } => {
                match self.release_ring(state, start, attached, p, inside) {
                    ControlFlow::Continue(edit) => edit,
                    ControlFlow::Break(action) => return Some(action),
                }
            }
            Gesture::Draw {
                start,
                pressed,
                id,
                text,
            } => match self.release_draw(state, (start, pressed), id, text, p, inside) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::Move {
                start,
                ids,
                clicked,
            } => match self.release_move(state, start, ids, clicked, p, bounds) {
                ControlFlow::Continue(edit) => edit,
                ControlFlow::Break(action) => return Some(action),
            },
            Gesture::StretchBond { start, plan } => {
                match self.release_stretch(start, plan, p, inside) {
                    ControlFlow::Continue(edit) => edit,
                    ControlFlow::Break(action) => return Some(action),
                }
            }
            Gesture::Select { start } => {
                let polygon = vec![start, World::new(p.x, start.y), p, World::new(start.x, p.y)];
                Edit::Select(region_selection(
                    self.doc,
                    self.drawing_selected(),
                    &polygon,
                    state.modifiers,
                ))
            }
            Gesture::Lasso { mut points } => {
                points.push(p);
                Edit::Select(region_selection(
                    self.doc,
                    self.drawing_selected(),
                    &points,
                    state.modifiers,
                ))
            }
            Gesture::Pan { .. } | Gesture::Erase { .. } => {
                return Some(Action::request_redraw());
            }
        };
        let edit = match edit {
            Edit::Select(ids) => self.pointer_selection(ids, p),
            edit => edit,
        };
        let model_drag = match &edit {
            Edit::ModelView { .. } | Edit::ResizeModels { .. } => true,
            Edit::Move(ids, ..) | Edit::Transform { ids, .. } => {
                reshiki::models3d::shows_3d(self.doc, ids)
            }
            _ => false,
        };
        let edit = if self.keyboard_target.is_some() && model_drag {
            Edit::Release(Box::new(edit), p)
        } else {
            edit
        };
        Some(Action::publish(edit).and_capture())
    }
    fn release_graphic(
        &self,
        state: &State,
        start: World,
        p: World,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if self.tool == Tool::Graphic(GraphicKind::Path) {
            if !inside {
                return ControlFlow::Break(Action::request_redraw().and_capture());
            }
            let Some(stroke) = self.pen_stroke(start, p) else {
                return ControlFlow::Break(Action::request_redraw().and_capture());
            };
            return ControlFlow::Break(Action::publish(Edit::PenSegment(stroke)).and_capture());
        }
        if !inside
            || (start.distance(p) < self.camera.world_len(DRAG_SLOP_PX)
                && !matches!(
                    self.tool,
                    Tool::Graphic(GraphicKind::Symbol(_) | GraphicKind::Orbital(_))
                ))
        {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        let constrain = match self.tool {
            Tool::Graphic(kind) => self.graphic_constrain(kind, state.modifiers),
            _ => state.modifiers.shift() || self.graphics.constrain,
        };
        ControlFlow::Continue(
            if matches!(self.tool, Tool::Graphic(GraphicKind::Orbital(_))) {
                Edit::Orbital(
                    start,
                    p,
                    constrain,
                    self.graphics.snap && !state.modifiers.alt(),
                )
            } else {
                Edit::Graphic(start, p, constrain)
            },
        )
    }
    fn release_arrow_handle(
        &self,
        state: &State,
        id: u64,
        index: usize,
        p: World,
        bounds: Rectangle,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if !inside {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        let handle = ArrowHandle::from_index(index);
        let node = reshiki::arrows::node_handle(index);
        let clicked = self
            .doc
            .arrows
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.handle_point(index))
            .is_some_and(|handle| handle.distance(p) < self.camera.world_len(DRAG_SLOP_PX));
        if clicked && node.is_some() {
            return ControlFlow::Break(
                Action::publish(Edit::ArrowNodeClick(id, index)).and_capture(),
            );
        }
        if clicked && (self.tool == Tool::Arrow || handle.is_some_and(ArrowHandle::is_direction)) {
            if handle.is_some_and(ArrowHandle::is_direction) {
                return ControlFlow::Break(Action::request_redraw().and_capture());
            }
            return ControlFlow::Break(Action::publish(Edit::ArrowClick(id)).and_capture());
        }
        let end = if handle.is_some_and(ArrowHandle::is_endpoint) {
            self.doc
                .arrows
                .iter()
                .find(|a| a.id == id)
                .map(|a| self.arrow_end(state, a, index, p, bounds).0)
                .unwrap_or(p)
        } else {
            p
        };
        ControlFlow::Continue(Edit::ArrowHandle(id, index, end))
    }
    fn release_transform(
        &self,
        state: &mut State,
        drag: TransformDrag,
        p: World,
        position: Point,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if inside && drag.is_click(p, self.camera.zoom) {
            let now = iced::time::Instant::now();
            let repeated = state.last_transform_click.take().is_some_and(|last| {
                last.handle == drag.handle
                    && last.ids == drag.ids
                    && last.position.distance(position) < DOUBLE_CLICK_SLOP_PX
                    && now.duration_since(last.at) < DOUBLE_CLICK_INTERVAL
            });
            // The numeric Scale field scales the drawing, never a model frame.
            if repeated && !drag.resizes_models() {
                return ControlFlow::Break(
                    Action::publish(Edit::BeginTransform(drag.handle.field())).and_capture(),
                );
            }
            state.last_transform_click = Some(HandleClick {
                at: now,
                handle: drag.handle,
                ids: drag.ids,
                position,
            });
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        state.last_transform_click = None;
        ControlFlow::Continue(drag.into_edit(p, state.modifiers.shift()))
    }
    fn release_tilt(
        &self,
        state: &State,
        drag: tilt::TiltDrag,
        position: Point,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if !inside || self.tool != Tool::Tilt {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        let (x, y) = drag.angles(position, state.modifiers.shift());
        ControlFlow::Continue(if tilt::wrap(x) == 0. && tilt::wrap(y) == 0. {
            Edit::Select(drag.ids)
        } else {
            Edit::Tilt {
                ids: drag.ids,
                x,
                y,
            }
        })
    }
    fn release_stretch(
        &self,
        start: World,
        plan: reshiki::editing::reference::Stretch,
        p: World,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if !inside || start.distance(p) < self.camera.world_len(CLICK_SLOP_PX) {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        ControlFlow::Continue(Edit::StretchBond {
            fixed: plan.fixed,
            moving: plan.moving,
            length: plan.dragged_length(World::new(p.x - start.x, p.y - start.y)),
        })
    }
    fn release_ring(
        &self,
        state: &State,
        start: World,
        attached: bool,
        p: World,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        if !inside {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        if self.tool == Tool::Template {
            let (anchor, direction) = self.template_gesture(start, p, state.modifiers);
            return ControlFlow::Continue(Edit::Template(anchor, direction));
        }
        let (anchor, direction) = self.ring_drag(start, p, attached, state.modifiers);
        ControlFlow::Continue(
            if let Some(size) = delocalized_ring_size(self.tool, self.ring_size, state.modifiers) {
                Edit::DelocalizedRing(anchor, direction, size)
            } else if let Tool::RingPreset(preset) = self.tool {
                Edit::RingPreset(
                    preset,
                    anchor,
                    direction,
                    state.modifiers.alt(),
                    state.modifiers.shift(),
                )
            } else {
                Edit::Ring(anchor, direction)
            },
        )
    }
    fn release_draw(
        &self,
        state: &State,
        origin: (World, World),
        id: Option<u64>,
        text: Option<u64>,
        p: World,
        inside: bool,
    ) -> ControlFlow<Action<Edit>, Edit> {
        let (start, pressed) = origin;
        if !inside {
            return ControlFlow::Break(Action::request_redraw().and_capture());
        }
        ControlFlow::Continue(
            if pressed.distance(p) < self.camera.world_len(DRAG_SLOP_PX) {
                if text.is_some() {
                    Edit::TextBond {
                        source: id,
                        source_text: text,
                        start,
                        end: None,
                        target: None,
                        target_text: None,
                    }
                } else if self.arrow_attach_mode() {
                    Edit::ArrowTarget(p, state.modifiers.alt())
                } else {
                    Edit::Click(p)
                }
            } else {
                let origin = id
                    .and_then(|id| self.doc.atom(id).map(|a| a.position))
                    .unwrap_or(start);
                let target = if self.tool == Tool::Arrow {
                    Ok(BondTarget {
                        end: arrow_endpoint(
                            start,
                            p,
                            self.bond_drawing.fixed_angles && !state.modifiers.alt(),
                        ),
                        atom: None,
                        text: None,
                        plane: None,
                    })
                } else {
                    state.scene.borrow_mut().bond_target(
                        self.doc,
                        (origin, p),
                        (id, text),
                        12.0 / self.camera.zoom,
                        self.bond_drawing.unconstrained(state.modifiers.alt()),
                        self.tool,
                    )
                };
                let BondTarget {
                    end,
                    atom: target,
                    text: target_text,
                    plane,
                } = match target {
                    Ok(target) => target,
                    Err(reason) => return ControlFlow::Continue(Edit::TextBondRefused(reason)),
                };
                if text.is_some() || target_text.is_some() {
                    Edit::TextBond {
                        source: id,
                        source_text: text,
                        start: origin,
                        end: Some(end),
                        target,
                        target_text,
                    }
                } else if self.tool != Tool::Arrow
                    && target.is_none()
                    && let Some((id, endpoint)) = id.zip(plane)
                {
                    Edit::PlaneBond(id, endpoint)
                } else {
                    Edit::Bond(origin, end, id, target)
                }
            },
        )
    }
    pub(in crate::canvas) fn release_move(
        &self,
        state: &mut State,
        start: World,
        ids: Vec<u64>,
        clicked: Vec<u64>,
        p: World,
        bounds: Rectangle,
    ) -> ControlFlow<Action<Edit>, Edit> {
        let press = state.selection_press.take();
        let selected = self.drawing_selected();
        let click = start.distance(p) < self.camera.world_len(CLICK_SLOP_PX);
        if click
            && self.tool.selects()
            && state.modifiers.shift()
            && let Some((target, position)) = press
        {
            state.last_click = None;
            let edit = Edit::Select(self.release_shift_click(state, target, position, &clicked)?);
            let double = state
                .shift_click
                .as_ref()
                .is_some_and(|click| click.before.is_none());
            return ControlFlow::Continue(
                self.finish_selection_click(state, edit, p, bounds, double),
            );
        }
        state.shift_click = None;
        let edit = if click {
            if !state.modifiers.shift()
                && let [id] = selected
                && clicked.as_slice() == [*id]
                && let Some(g) = self.doc.graphics.iter().find(|g| g.id == *id)
                && let Some(mo) = &g.mo
                && let Some((column, index)) = mo.level_at_with_style(g, p, &self.doc.drawing_style)
            {
                state.last_click = None;
                return ControlFlow::Continue(Edit::MoLevelClick(*id, column, index));
            }
            if !state.modifiers.shift()
                && !matches!(press, Some((SelectionTarget::Spectrum { .. }, _)))
                && let Some(label) = hit_object(self.doc, p, self.camera.world_len(HANDLE_PICK_PX))
                    .filter(|id| {
                        self.doc.annotations.iter().any(|a| a.id == *id)
                            || self
                                .doc
                                .graphics
                                .iter()
                                .any(|g| g.id == *id && reshiki::shape_text::supports(g))
                    })
            {
                let now = iced::time::Instant::now();
                if state.last_click.is_some_and(|(time, id)| {
                    id == label && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
                }) {
                    state.last_click = None;
                    return ControlFlow::Break(
                        Action::publish(Edit::BeginText(label)).and_capture(),
                    );
                }
                state.last_click = Some((now, label));
            } else if let Some(atom) = clicked
                .first()
                .copied()
                .filter(|id| self.doc.atom(*id).is_some())
                // A click into the selected object picks a piece of it.
                .filter(|_| {
                    !(clicked.len() < selected.len()
                        && clicked.iter().all(|id| selected.contains(id)))
                })
            {
                let now = iced::time::Instant::now();
                if !state.modifiers.shift()
                    && state.last_click.is_some_and(|(time, id)| {
                        id == atom && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
                    })
                {
                    state.last_click = None;
                    let connected = self.connected_group(atom).unwrap_or(ids);
                    let edit = self.finish_selection_click(
                        state,
                        self.pointer_selection(connected, p),
                        p,
                        bounds,
                        true,
                    );
                    return ControlFlow::Break(Action::publish(edit).and_capture());
                }
                state.last_click = Some((now, atom));
            }
            if state.modifiers.shift() {
                Edit::Select(toggle_click(selected, &clicked))
            } else if !state.modifiers.alt()
                && selected.len() >= 2
                && !clicked.is_empty()
                && clicked.len() < selected.len()
                && clicked.iter().all(|id| selected.contains(id))
            {
                // A plain click on a piece of a 2+ selection designates the
                // whole object it belongs to as the key object, ahead of the
                // bond-pick below: a bond inside the selection is a piece of
                // its molecule, not a fresh selection. A drag above already
                // moved the selection.
                Edit::DesignateKeyObject(clicked)
            } else if let [a, b] = clicked.as_slice()
                && selected_bond_at(self.doc, start, self.camera.world_len(PICK_RADIUS_PX))
                    .is_some_and(|(x, y)| (x == *a && y == *b) || (x == *b && y == *a))
            {
                Edit::SelectBond(*a, *b, p)
            } else {
                Edit::Select(clicked)
            }
        } else {
            state.last_click = None;
            let (delta, _) = self.move_delta(
                state,
                &ids,
                World::new(p.x - start.x, p.y - start.y),
                bounds,
            );
            if self.copies(state.modifiers) {
                Edit::Duplicate(ids, delta.x, delta.y)
            } else {
                Edit::Move(ids, delta.x, delta.y)
            }
        };
        ControlFlow::Continue(if click {
            self.finish_selection_click(state, edit, p, bounds, false)
        } else {
            edit
        })
    }

    fn finish_selection_click(
        &self,
        state: &mut State,
        edit: Edit,
        point: World,
        paper: Rectangle,
        double: bool,
    ) -> Edit {
        if self.selection_inspector_inset == 0. || !self.tool.selects() {
            return edit;
        }
        let (ids, bond) = match edit {
            Edit::Select(ids) | Edit::SelectAt(ids, _) if !ids.is_empty() => (ids, None),
            Edit::SelectBond(a, b, _) => (vec![a, b], Some((a, b))),
            edit => return edit,
        };
        let right = (paper.width - self.selection_inspector_inset).max(0.);
        if self.camera.screen(point, paper).x <= right {
            return match bond {
                Some((a, b)) => Edit::SelectBond(a, b, point),
                None => Edit::SelectAt(ids, point),
            };
        }
        state.selection_reveal = (!double).then(|| SelectionReveal {
            at: iced::time::Instant::now() + DOUBLE_CLICK_INTERVAL,
            ids: ids.clone(),
            point,
            scope: self.selection_scope,
        });
        Edit::SelectBeforeInspector { ids, bond, point }
    }

    fn release_shift_click(
        &self,
        state: &mut State,
        target: SelectionTarget,
        position: Point,
        clicked: &[u64],
    ) -> ControlFlow<Action<Edit>, Vec<u64>> {
        let now = iced::time::Instant::now();
        let selected = self.drawing_selected();
        if let Some(mut first) = state.shift_click.take()
            && now.duration_since(first.at) < DOUBLE_CLICK_INTERVAL
            && first.position.distance(position) < DOUBLE_CLICK_SLOP_PX
            && self.selected_model_view.is_none()
            && first.after == selected
            && first.target.matches_shift_click(target)
        {
            let Some(before) = first.before.take() else {
                state.shift_click = Some(first);
                return ControlFlow::Break(Action::request_redraw().and_capture());
            };
            let expanded = if let Some(atom) = target.fragment_atom(self.doc) {
                self.connected_group(atom)
            } else if let SelectionTarget::Item(id) | SelectionTarget::Spectrum { curve: id, .. } =
                target
            {
                Some(
                    self.doc
                        .expand_groups(&reshiki::shape_text::with_holders(self.doc, &[id])),
                )
            } else {
                None
            };
            let after = toggle_click(&before, expanded.as_deref().unwrap_or(clicked));
            first.at = now;
            first.target = target;
            first.position = position;
            first.after = after.clone();
            state.shift_click = Some(first);
            return ControlFlow::Continue(after);
        }

        let after = toggle_click(selected, clicked);
        state.shift_click = Some(ShiftClick {
            at: now,
            target,
            position,
            before: Some(selected.to_vec()),
            after: after.clone(),
        });
        ControlFlow::Continue(after)
    }

    fn connected_group(&self, atom: u64) -> Option<Vec<u64>> {
        reshiki::editing::groups(self.doc, &self.doc.all_ids())
            .into_iter()
            .find(|g| g.contains(&atom))
            .map(|group| self.doc.expand_groups(&group))
    }
}
