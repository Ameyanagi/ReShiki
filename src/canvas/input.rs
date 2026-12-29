//! Pointer and keyboard events on the molecule canvas.

pub(super) mod equipment_trial;
mod motion;
mod press;
mod release;
pub(super) mod touch;
pub(super) mod tube_bend;

use crate::canvas::pick::{HANDLE_PICK_PX, PICK_RADIUS_PX};
use crate::canvas::{Edit, Gesture, Handle, MoleculeCanvas, Navigation, State, Tool, optimization};
use iced::keyboard::{Key, key::Named};
use iced::widget::canvas::Action;
use iced::{Event, Point, Rectangle, mouse};

impl MoleculeCanvas<'_> {
    pub(super) fn handle_event(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Edit>> {
        if self.selection_inspector_inset == 0.
            || state
                .selection_reveal
                .as_ref()
                .is_some_and(|reveal| reveal.scope != self.selection_scope)
            || matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
                    | Event::Touch(
                        iced::touch::Event::FingerPressed { .. }
                            | iced::touch::Event::FingerMoved { .. }
                    )
                    | Event::Window(iced::window::Event::Unfocused)
                    | Event::Keyboard(iced::keyboard::Event::KeyPressed {
                        key: Key::Named(Named::Escape),
                        ..
                    })
            )
        {
            state.selection_reveal = None;
        }
        if let Event::Window(iced::window::Event::RedrawRequested(now)) = event
            && state
                .selection_reveal
                .as_ref()
                .is_some_and(|reveal| *now >= reveal.at)
            && let Some(reveal) = state.selection_reveal.take()
            && self.tool.selects()
            && self.selected == reveal.ids
        {
            return Some(Action::publish(Edit::RevealSelection(reveal.point)));
        }
        if let Event::Touch(event) = event {
            // The owning finger must keep feeding touch_mouse after its press
            // captures a bend. An unrelated touch cannot release a mouse drag.
            if state.tube_bend_capture.is_some() && !state.touch.owns_mouse() {
                state.touch = Default::default();
                return Some(Action::capture());
            }
            return self.touch_event(state, *event, bounds);
        }
        if matches!(
            event,
            Event::Window(iced::window::Event::Unfocused)
                | Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                    ..
                })
        ) {
            state.touch = Default::default();
            state.blank_tap = None;
        }
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
                | Event::Keyboard(iced::keyboard::Event::KeyPressed { .. })
        ) {
            state.blank_tap = None;
        }
        if let Event::Window(iced::window::Event::RedrawRequested(now)) = event
            && state
                .touch
                .deadline()
                .is_some_and(|deadline| *now >= deadline)
        {
            return self.touch_long_press(state, bounds);
        }
        let canvas_bounds = bounds;
        let bounds = self.guides.paper(bounds);
        // Iced may dispatch a batch with the final cursor position. Preserve the
        // position carried by each motion event so fast drags retain their origin.
        let was_inside = state.cursor.is_some_and(|p| bounds.contains(p));
        let pointer_moved = matches!(event, Event::Mouse(mouse::Event::CursorMoved { position }) if state.cursor != Some(*position));
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event {
            state.cursor = Some(*position);
        }
        if let Event::Keyboard(
            iced::keyboard::Event::ModifiersChanged(modifiers)
            | iced::keyboard::Event::KeyPressed { modifiers, .. }
            | iced::keyboard::Event::KeyReleased { modifiers, .. },
        ) = event
        {
            if state.modifiers != *modifiers {
                state.shift_click = None;
            }
            state.modifiers = *modifiers;
        }
        let drag_release = (state.tube_bend_capture.is_some() || state.scissors.dragging())
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            );
        let position = if drag_release {
            // A button-up can carry a new cursor even when no motion packet
            // preceded it. Do not substitute an old off-canvas position.
            cursor
                .position()
                .or_else(|| state.cursor.filter(|point| bounds.contains(*point)))
        } else {
            state.cursor.or(cursor.position())
        };
        if drag_release {
            state.cursor = position;
        }
        let point = position.map(|p| Point::new(p.x - bounds.x, p.y - bounds.y));
        let inside = point.is_some_and(|p| Rectangle::with_size(bounds.size()).contains(p));
        if let Some(action) = self.tube_bend_event(state, event, bounds, point, inside) {
            return Some(action);
        }
        if let Some(action) = self.equipment_trial_event(state, event, bounds, point, inside) {
            return Some(action);
        }
        if self.equipment_authoring.is_some() && !matches!(state.gesture, Some(Gesture::Pan { .. }))
        {
            state.end_gesture();
            state.last_click = None;
        }
        if let Some(context) = self.optimizer {
            return optimization::update(self, context, state, event, bounds, point, inside)
                .or_else(|| state.touch.deadline().map(Action::request_redraw_at));
        }
        state.relaxation = None;
        if self.tool == Tool::MsScissors && state.gesture.is_none() {
            let completed = match event {
                Event::Mouse(mouse::Event::CursorMoved { .. }) if state.scissors.dragging() => {
                    state.scissors.track(self.camera.world(point?, bounds));
                    return Some(Action::request_redraw().and_capture());
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                    if state.scissors.dragging() =>
                {
                    let _frame = super::cache::Frame::begin(&state.scene, self.doc);
                    Some(state.scissors.finish(
                        self.doc,
                        self.camera,
                        point.map(|p| self.camera.world(p, bounds)),
                        &mut state.scene.borrow_mut().scissors,
                    ))
                }
                Event::Mouse(mouse::Event::CursorMoved { .. }) if inside || was_inside => {
                    return Some(Action::request_redraw());
                }
                // The selection is still present, but hidden during a measurement.
                // Never let these keys fall through to its document shortcuts.
                Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: Key::Named(Named::Delete | Named::Backspace),
                    ..
                }) => {
                    state.scissors.clear();
                    Some(true)
                }
                Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key:
                        Key::Named(
                            Named::ArrowLeft
                            | Named::ArrowRight
                            | Named::ArrowUp
                            | Named::ArrowDown,
                        ),
                    ..
                }) => return Some(Action::capture()),
                Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: Key::Character(c),
                    modifiers,
                    ..
                }) if modifiers.command()
                    && !modifiers.alt()
                    && (c.eq_ignore_ascii_case("z")
                        || (crate::platform::windows() && c.eq_ignore_ascii_case("y"))) =>
                {
                    let _frame = super::cache::Frame::begin(&state.scene, self.doc);
                    Some(
                        state
                            .scissors
                            .step_history(modifiers.shift() || c.eq_ignore_ascii_case("y")),
                    )
                }
                _ => None,
            };
            if let Some(completed) = completed {
                let action = if completed {
                    let fragments = state.scissors.readouts(
                        self.doc,
                        &mut state.scene.get_mut().scissors,
                        self.ms_ion,
                    );
                    Action::publish(Edit::MsFragments(fragments))
                } else {
                    Action::request_redraw()
                };
                return Some(action.and_capture());
            }
        }
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) && !inside
            || matches!(
                event,
                Event::Keyboard(iced::keyboard::Event::KeyPressed { .. })
                    | Event::Window(iced::window::Event::Unfocused)
                    | Event::Mouse(
                        mouse::Event::ButtonPressed(mouse::Button::Right | mouse::Button::Middle)
                            | mouse::Event::WheelScrolled { .. }
                            | mouse::Event::CursorLeft
                    )
            )
        {
            state.last_transform_click = None;
            // A held Shift key can send repeat presses between pointer clicks;
            // only modifier keys (pressed or repeating) keep the pair.
            if !matches!(
                event,
                Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key: Key::Named(Named::Shift | Named::Control | Named::Alt | Named::Super),
                    ..
                })
            ) {
                state.shift_click = None;
            }
        }
        match event {
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(_)) => {
                Some(Action::request_redraw())
            }
            Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) => {
                let dragging_scissors = state.scissors.dragging();
                let cancelled = state.cancel_gesture();
                if matches!(cancelled, Some(Gesture::Erase { .. })) {
                    return Some(Action::publish(Edit::EraseEnd).and_capture());
                }
                if cancelled.is_some() || dragging_scissors {
                    return Some(Action::request_redraw().and_capture());
                }
                if self.arrows.source.is_some() {
                    Some(Action::publish(Edit::CancelArrowSource).and_capture())
                } else {
                    Some(Action::request_redraw())
                }
            }
            Event::Window(iced::window::Event::Unfocused) => {
                let erasing = matches!(state.cancel_gesture(), Some(Gesture::Erase { .. }));
                state.last_click = None;
                state.cursor = None;
                Some(Action::publish(if erasing {
                    Edit::EraseEnd
                } else {
                    Edit::Hover(None)
                }))
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                state.cursor = None;
                state.hovering = false;
                state.bond_text_hover = None;
                if matches!(state.gesture, Some(Gesture::Erase { .. })) {
                    state.gesture = None;
                    return Some(Action::publish(Edit::EraseEnd));
                }
                Some(Action::publish(Edit::Hover(None)))
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta })
                if inside && state.gesture.is_none() =>
            {
                let (x, y, zoom_amount) = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (*x * 40., *y * 40., *y * 0.12),
                    mouse::ScrollDelta::Pixels { x, y } => (*x, *y, *y * 0.003),
                };
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                // A trackpad pinch arrives as Control-scroll.
                let navigation =
                    if state.modifiers.command() || crate::platform::control(state.modifiers) {
                        Navigation::Zoom(zoom_amount.exp())
                    } else {
                        Navigation::Pan(iced::Vector::new(x, y))
                    };
                let point = point?;
                let edit = Edit::Navigate(
                    navigation,
                    iced::Vector::new(point.x - bounds.width / 2., point.y - bounds.height / 2.),
                );
                Some(Action::publish(edit).and_capture())
            }
            // macOS can report Control-click as a secondary click.
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
                if inside
                    && self.tool == Tool::Template
                    && crate::platform::control(state.modifiers) =>
            {
                if matches!(
                    state.gesture,
                    Some(Gesture::Move { .. } | Gesture::MoveModelView { .. })
                ) {
                    state.end_gesture();
                }
                state.gesture = Some(Gesture::Ring {
                    start: self.camera.world(point?, bounds),
                    attached: true,
                });
                Some(Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) if inside => {
                self.right_press(state, point, bounds, canvas_bounds)
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) if inside => {
                if matches!(
                    state.gesture,
                    Some(Gesture::Move { .. } | Gesture::MoveModelView { .. })
                ) {
                    state.end_gesture();
                }
                state.gesture = Some(Gesture::Pan { last: point? });
                Some(Action::capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if inside => {
                state.selection_press = None;
                let action = self.left_press(state, point, bounds);
                if state.shift_click.as_ref().is_some_and(|click| {
                    state.selection_press.is_none()
                        || self.selected_model_view.is_some()
                        || click.after != self.drawing_selected()
                }) {
                    state.shift_click = None;
                }
                action
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                self.cursor_moved(state, point, bounds, inside, was_inside, pointer_moved)
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => {
                self.button_released(state, point, bounds, inside)
            }
            // The morph plays frame by frame without rebuilding the app.
            Event::Window(iced::window::Event::RedrawRequested(now))
                if self.morph(*now).is_some() =>
            {
                Some(Action::request_redraw())
            }
            Event::Window(iced::window::Event::RedrawRequested(now)) => self
                .model_generation
                .map(|generation| generation.next_tick(*now))
                .into_iter()
                .chain(state.touch.deadline())
                .chain(state.selection_reveal.as_ref().map(|reveal| reveal.at))
                .min()
                .map(Action::request_redraw_at),
            _ => None,
        }
    }
    pub(super) fn pointer_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let bounds = self.guides.paper(bounds);
        let drawing_cursor = if self.guides.crosshair {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::Idle
        };
        // An armed eyedropper shows the closest cursor Iced has for one:
        // winit offers no pipette icon, so the pick reads as a crosshair
        // until the sample lands.
        if self.color_pick {
            return mouse::Interaction::Crosshair;
        }
        if self.tool == Tool::MsScissors
            && let Some(point) = cursor.position_in(bounds)
        {
            return state
                .scissors
                .cursor(self.camera.world(point, bounds), self.camera);
        }
        if let Some(bend) = self.tube_bend {
            if matches!(state.gesture, Some(Gesture::Pan { .. }))
                || bend.can_rotate
                    && state
                        .tube_bend_capture
                        .is_some_and(|capture| capture.token == bend.token)
            {
                return mouse::Interaction::Grabbing;
            } else if state.gesture.is_none()
                && cursor.position_in(bounds).is_some_and(|point| {
                    bend.hit(self.camera.world(point, bounds), self.camera.world_len(10.))
                })
            {
                return mouse::Interaction::Grab;
            }
        }
        if self.equipment_authoring.is_some() && cursor.is_over(bounds) {
            return drawing_cursor;
        }
        if let Some(Gesture::Transform(drag)) = &state.gesture {
            return if matches!(drag.handle, Handle::Rotate) {
                mouse::Interaction::Grabbing
            } else {
                drag.handle.cursor()
            };
        }
        if matches!(
            state.gesture,
            Some(
                Gesture::ArrowHandle { .. }
                    | Gesture::Turn(_)
                    | Gesture::TurnPath(_)
                    | Gesture::TurnMo(_)
            )
        ) {
            return mouse::Interaction::Grabbing;
        }
        if matches!(state.gesture, Some(Gesture::MoveModelView { .. })) {
            return mouse::Interaction::Move;
        }
        if let Some(Gesture::PieceHandle { handle, .. }) = &state.gesture {
            return if handle.toggle {
                mouse::Interaction::Pointer
            } else {
                mouse::Interaction::Grabbing
            };
        }
        if state.gesture.is_none()
            && self.tool.selects()
            && !state.modifiers.alt()
            && let Some(p) = cursor.position_in(bounds)
            && let Some((_, handle)) = self.piece_handle_at(self.camera.world(p, bounds))
        {
            return if handle.toggle {
                mouse::Interaction::Pointer
            } else {
                mouse::Interaction::Grab
            };
        }
        if let Some(Gesture::Move { ids, .. }) = &state.gesture
            && reshiki::models3d::shows_3d(self.doc, ids)
        {
            return if self.copies(state.modifiers) {
                mouse::Interaction::Copy
            } else {
                mouse::Interaction::Move
            };
        }
        if let Tool::StretchBond { fixed, moving } = self.tool
            && cursor.is_over(bounds)
        {
            if matches!(state.gesture, Some(Gesture::StretchBond { .. })) {
                return mouse::Interaction::Grabbing;
            }
            if let Some(p) = cursor.position_in(bounds) {
                // Its own statement, so the scene borrow ends before the hit test takes it again.
                let plan = state.scene.borrow_mut().stretch(self.doc, fixed, moving);
                if let Some(plan) = plan
                    && crate::canvas::hit::hit_selection_cached(
                        self.doc,
                        self.camera.world(p, bounds),
                        self.camera.world_len(PICK_RADIUS_PX),
                        &mut state.scene.borrow_mut(),
                    )
                    .iter()
                    .any(|id| plan.ids.contains(id))
                {
                    return mouse::Interaction::Grab;
                }
            }
            return drawing_cursor;
        }
        if self.tool == Tool::Tilt && cursor.is_over(bounds) {
            return if matches!(state.gesture, Some(Gesture::Tilt(_))) {
                mouse::Interaction::Grabbing
            } else {
                mouse::Interaction::Grab
            };
        }
        if self.tool == Tool::Erase && cursor.is_over(bounds) {
            return drawing_cursor;
        }
        if self.selected.len() == 1
            && let Some(p) = cursor.position_in(bounds)
        {
            let p = self.camera.world(p, bounds);
            if self
                .doc
                .arrows
                .iter()
                .filter(|a| self.selected.contains(&a.id) && self.doc.atom_visible(a.id))
                .any(|a| {
                    a.handle_at(p, self.camera.world_len(HANDLE_PICK_PX))
                        .is_some()
                })
            {
                return mouse::Interaction::Grab;
            }
            // Edit points adds a node where the shaft is clicked.
            if self.tool == Tool::EditPoints
                && self.doc.arrows.iter().any(|a| {
                    self.selected.contains(&a.id)
                        && a.kind != "bent"
                        && a.nearest_shaft_point(p).2 < self.camera.world_len(PICK_RADIUS_PX)
                })
            {
                return drawing_cursor;
            }
        }
        if cursor.is_over(bounds) {
            if self.tool.selects() {
                let _frame = super::cache::Frame::begin(&state.scene, self.doc);
                if !self.reviewing_pair
                    && let Some(selection) = self.selection_box(state, bounds)
                    && let Some(p) = cursor.position()
                    && let Some(handle) = selection.hit(Point::new(p.x - bounds.x, p.y - bounds.y))
                {
                    return handle.cursor();
                }
                if let Some(p) = cursor.position_in(bounds) {
                    let p = self.camera.world(p, bounds);
                    if self.model_view_move_target(state, p, bounds).is_some() {
                        return mouse::Interaction::Move;
                    }
                    if self.model_frame_hit(state, p, bounds).is_some() {
                        return if self.copies(state.modifiers) {
                            mouse::Interaction::Copy
                        } else {
                            mouse::Interaction::Move
                        };
                    }
                    if self.turn_target(state, p).is_some()
                        || (!state.modifiers.alt()
                            && !super::command_held(state.modifiers)
                            && self.mo_picture_at(p).is_some())
                    {
                        return mouse::Interaction::Grab;
                    }
                }
                mouse::Interaction::default()
            } else {
                drawing_cursor
            }
        } else {
            mouse::Interaction::default()
        }
    }
}
