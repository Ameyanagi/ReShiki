//! Touch ownership and gestures, using the ordinary mouse paths for editing.

use crate::canvas::pick::{DRAG_SLOP_PX, PICK_RADIUS_PX};
use crate::canvas::{
    DOUBLE_CLICK_INTERVAL, Edit, Gesture, MoleculeCanvas, Navigation, State, Tool, hit_object,
    nearest_atom, nearest_bond, optimization,
};
use iced::time::{Duration, Instant};
use iced::widget::canvas::Action;
use iced::{Event, Point, Rectangle, Vector, mouse, touch};

const LONG_PRESS: Duration = Duration::from_millis(500);
/// On a phone, how far a tap may land from the atom or bond it means, and how
/// far a fingertip rolls before it is a drag.
const FINGER_ATOM_PX: f32 = 22.;
const FINGER_BOND_PX: f32 = 14.;
const FINGER_SLOP_PX: f32 = 10.;
const BLANK_DOUBLE_TAP_PX: f32 = 24.;

#[derive(Default)]
pub(in crate::canvas) struct Touch {
    fingers: Vec<(touch::Finger, Point)>,
    pending: Option<(Point, Instant)>,
    mouse_down: bool,
    /// Once navigation starts, no remaining finger resumes drawing until all lift.
    navigating: bool,
}

impl Touch {
    pub(super) fn owns_mouse(&self) -> bool {
        self.mouse_down && !self.navigating && self.fingers.len() == 1
    }

    /// A finger is on the drawing, from the press the canvas captured.
    pub(in crate::canvas) fn down(&self) -> bool {
        !self.fingers.is_empty()
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending.map(|(_, pressed)| pressed + LONG_PRESS)
    }
}

impl MoleculeCanvas<'_> {
    pub(super) fn touch_event(
        &self,
        state: &mut State,
        event: touch::Event,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        let paper = self.guides.paper(bounds);
        match event {
            touch::Event::FingerPressed { id, position } => {
                if !paper.contains(position) {
                    state.blank_tap = None;
                    return None;
                }
                state.touch.fingers.push((id, position));
                if state.touch.fingers.len() == 1 {
                    state.cursor = Some(position);
                    // Wait for tap/drag intent so a long-press or a second finger
                    // cannot place an atom or start an eraser stroke.
                    state.touch.pending = Some((position, Instant::now()));
                    return Some(Action::request_redraw_at(state.touch.deadline()?).and_capture());
                }
                state.touch.pending = None;
                state.touch.mouse_down = false;
                state.touch.navigating = true;
                Some(Self::cancel_touch_edit(state))
            }
            touch::Event::FingerMoved { id, position } => {
                let index = state
                    .touch
                    .fingers
                    .iter()
                    .position(|(finger, _)| *finger == id)?;
                if index >= 2 {
                    state.touch.fingers.get_mut(index)?.1 = position;
                    return Some(Action::capture());
                }
                if let [first, second, ..] = state.touch.fingers.as_mut_slice() {
                    let before = [first.1, second.1];
                    if index == 0 {
                        first.1 = position;
                    } else {
                        second.1 = position;
                    }
                    let after = [first.1, second.1];
                    let (navigation, midpoint) = pinch(before, after);
                    let offset = Vector::new(
                        midpoint.x - paper.x - paper.width / 2.,
                        midpoint.y - paper.y - paper.height / 2.,
                    );
                    return Some(Action::publish(Edit::Navigate(navigation, offset)).and_capture());
                }
                state.touch.fingers.first_mut()?.1 = position;
                if state.touch.navigating {
                    return Some(Action::capture());
                }
                if let Some((start, _)) = state.touch.pending {
                    let slop = if self.phone {
                        FINGER_SLOP_PX
                    } else {
                        DRAG_SLOP_PX
                    };
                    if start.distance(position) <= slop {
                        state.cursor = Some(position);
                        return Some(
                            Action::request_redraw_at(state.touch.deadline()?).and_capture(),
                        );
                    }
                    state.touch.pending = None;
                    state.blank_tap = None;
                    // A measurement commits on a tap. A dragged first finger
                    // may become a pinch, so it must not record a point yet.
                    // Erasing commits as it moves, so a phone erases by taps.
                    if self.equipment_authoring.is_some_and(|c| c.trial.is_none())
                        || (self.phone && self.tool == Tool::Erase)
                    {
                        state.touch.navigating = true;
                        return Some(Action::capture());
                    }
                    state.touch.mouse_down = true;
                    let start = self.aim(start, paper, true);
                    let press = [
                        mouse::Event::CursorMoved { position: start },
                        mouse::Event::ButtonPressed(mouse::Button::Left),
                    ];
                    if self.phone {
                        let action = self.touch_mouse(state, press, bounds);
                        if state.dragging() {
                            // The next move or the lift carries the drag on.
                            return Some(action);
                        }
                        // This press edits at once, as placing an atom does.
                        // Only a tap may do that: this finger may yet pinch.
                        state.touch.mouse_down = false;
                        state.touch.navigating = true;
                        return Some(Action::capture());
                    }
                    return Some(
                        self.touch_mouse(
                            state,
                            press
                                .into_iter()
                                .chain([mouse::Event::CursorMoved { position }]),
                            bounds,
                        ),
                    );
                }
                Some(if state.touch.mouse_down {
                    self.touch_mouse(state, [mouse::Event::CursorMoved { position }], bounds)
                } else {
                    Action::capture()
                })
            }
            touch::Event::FingerLifted { id, position }
            | touch::Event::FingerLost { id, position } => {
                let index = state
                    .touch
                    .fingers
                    .iter()
                    .position(|(finger, _)| *finger == id)?;
                let mut position = position;
                if matches!(event, touch::Event::FingerLost { .. })
                    && (self.phone
                        || state.equipment_trial.is_some()
                        || state.tube_bend_capture.is_some()
                        || state.scissors.dragging())
                {
                    let action = Self::cancel_touch_edit(state);
                    state.touch.fingers.remove(index);
                    if state.touch.fingers.is_empty() {
                        state.touch = Touch::default();
                        state.cursor = None;
                    }
                    return Some(action);
                }
                let previous = state.blank_tap.take();
                let mut blank_tap = None;
                let mut edits = Vec::new();
                let active = !state.touch.navigating && index == 0;
                state.touch.fingers.remove(index);
                if active {
                    // A browser can join the last move to the lift. On a phone a
                    // finger that ends far from its press did not tap there.
                    if let Some((start, _)) = state.touch.pending.take()
                        && matches!(event, touch::Event::FingerLifted { .. })
                        && !(self.phone && start.distance(position) > FINGER_SLOP_PX)
                    {
                        let aimed = self.aim(start, paper, false);
                        if self.phone {
                            position = aimed;
                        }
                        let press = [
                            mouse::Event::CursorMoved { position: aimed },
                            mouse::Event::ButtonPressed(mouse::Button::Left),
                        ];
                        state.touch.mouse_down = true;
                        edits.extend(self.touch_mouse_edits(state, press, bounds));
                        if matches!(state.gesture, Some(Gesture::Select { .. }))
                            && state.selection_press.is_none()
                        {
                            state.last_click = None;
                            blank_tap = Some((start, aimed));
                        }
                    }
                    if state.touch.mouse_down {
                        let release = [
                            mouse::Event::CursorMoved { position },
                            mouse::Event::ButtonReleased(mouse::Button::Left),
                        ];
                        edits.extend(self.touch_mouse_edits(state, release, bounds));
                    }
                }
                if state.touch.fingers.is_empty() {
                    state.touch = Touch::default();
                    state.cursor = None;
                }
                if let Some((start, aimed)) = blank_tap
                    && self.phone
                    && self.tool == Tool::Select
                    && state.modifiers.is_empty()
                    && aimed == start
                    && self.doc.object_ids().next().is_some()
                    && is_empty_select_tap(&edits)
                {
                    let now = Instant::now();
                    if previous.is_some_and(|(at, time)| {
                        at.distance(start) <= BLANK_DOUBLE_TAP_PX
                            && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
                    }) {
                        return Some(Action::publish(Edit::Fit).and_capture());
                    }
                    state.blank_tap = Some((start, now));
                }
                Some(touch_action(edits))
            }
        }
    }

    /// Touches in a read-only editor: one finger pans, two pinch, and none
    /// becomes a tap, a long press or a drawing gesture.
    pub(in crate::canvas) fn viewer_touch(
        &self,
        state: &mut State,
        event: touch::Event,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        let action = if let touch::Event::FingerMoved { id, position } = event
            && let [(finger, last)] = state.touch.fingers.as_mut_slice()
            && *finger == id
        {
            let delta = position - *last;
            *last = position;
            Some(crate::canvas::viewer::pan(delta))
        } else {
            self.touch_event(state, event, bounds)
        };
        state.touch.pending = None;
        state.touch.navigating = true;
        state.cursor = None;
        action
    }

    pub(super) fn touch_long_press(
        &self,
        state: &mut State,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        let (position, _) = state.touch.pending.take()?;
        state.blank_tap = None;
        state.shift_click = None;
        let paper = self.guides.paper(bounds);
        let position = self.aim(position, paper, false);
        state.cursor = Some(position);
        self.right_press(
            state,
            Some(Point::new(position.x - paper.x, position.y - paper.y)),
            paper,
            bounds,
        )
    }

    /// The point a fingertip at `position` means on a phone: the atom or bond
    /// near it, or else the point itself. A drag moves only onto the atom a
    /// bond starts from, so nothing jumps under the finger.
    fn aim(&self, position: Point, paper: Rectangle, drag: bool) -> Point {
        if !self.phone {
            return position;
        }
        let origin = Vector::new(paper.x, paper.y);
        let p = self.camera.world(position - origin, paper);
        let radius = |px| self.camera.world_len(px);
        let atom = |px| {
            let id = nearest_atom(self.doc, p, radius(px))?;
            self.doc.atom(id).map(|atom| atom.position)
        };
        let bond = || {
            let bond = self
                .doc
                .bonds
                .get(nearest_bond(self.doc, p, radius(FINGER_BOND_PX))?)?;
            let a = self.doc.atom(bond.a)?.position;
            let b = self.doc.atom(bond.b)?.position;
            let along = (p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y);
            Some(a.lerp(
                b,
                (along / a.distance(b).powi(2).max(f32::EPSILON)).clamp(0., 1.),
            ))
        };
        let target = if drag {
            (self.tool == Tool::Atom || self.tool.bond_preset().is_some())
                .then(|| atom(FINGER_ATOM_PX))
                .flatten()
        } else if self.tool == Tool::Atom {
            atom(FINGER_ATOM_PX)
        } else if hit_object(self.doc, p, radius(PICK_RADIUS_PX))
            .is_some_and(|id| self.doc.atom(id).is_none())
        {
            // Text, an arrow or another object right under the finger.
            None
        } else {
            atom(PICK_RADIUS_PX)
                .or_else(bond)
                .or_else(|| atom(FINGER_ATOM_PX))
        };
        target.map_or(position, |p| self.camera.screen(p, paper) + origin)
    }

    fn cancel_touch_edit(state: &mut State) -> Action<Edit> {
        state.scissors.cancel();
        let bend = state
            .tube_bend_capture
            .take()
            .map(|capture| Edit::TubeBendAbort {
                token: capture.token,
            });
        let trial = state
            .equipment_trial
            .take()
            .map(|capture| capture.cancelled());
        let erasing = matches!(state.end_gesture(), Some(Gesture::Erase { .. }));
        state.last_click = None;
        state.blank_tap = None;
        state.selection_press = None;
        state.shift_click = None;
        state.last_transform_click = None;
        match bend
            .or(trial)
            .or_else(|| optimization::cancelled(state))
            .or(erasing.then_some(Edit::EraseEnd))
        {
            Some(edit) => Action::publish(edit).and_capture(),
            None => Action::publish(Edit::Hover(None)).and_capture(),
        }
    }

    fn touch_mouse_edits(
        &self,
        state: &mut State,
        events: impl IntoIterator<Item = mouse::Event>,
        bounds: Rectangle,
    ) -> Vec<Edit> {
        events
            .into_iter()
            .filter_map(|event| {
                self.handle_event(
                    state,
                    &Event::Mouse(event),
                    bounds,
                    mouse::Cursor::Unavailable,
                )
                .and_then(|action| action.into_inner().0)
            })
            .collect()
    }

    fn touch_mouse(
        &self,
        state: &mut State,
        events: impl IntoIterator<Item = mouse::Event>,
        bounds: Rectangle,
    ) -> Action<Edit> {
        touch_action(self.touch_mouse_edits(state, events, bounds))
    }
}

fn touch_action(edits: Vec<Edit>) -> Action<Edit> {
    if edits.is_empty() {
        Action::request_redraw().and_capture()
    } else {
        Action::publish(Edit::Touch(edits)).and_capture()
    }
}

fn is_empty_select_tap(edits: &[Edit]) -> bool {
    let mut cleared = false;
    for edit in edits {
        match edit {
            edit if edit.is_hover() => {}
            Edit::Select(ids) | Edit::SelectAt(ids, _) if ids.is_empty() => cleared = true,
            _ => return false,
        }
    }
    cleared
}

/// Zoom about the old midpoint, then translate it to the new midpoint. Keep
/// these in screen coordinates so batched events use the current app camera.
fn pinch(before: [Point; 2], after: [Point; 2]) -> (Navigation, Point) {
    let midpoint = |points: [Point; 2]| {
        Point::new(
            (points[0].x + points[1].x) / 2.,
            (points[0].y + points[1].y) / 2.,
        )
    };
    let old_midpoint = midpoint(before);
    let old_distance = before[0].distance(before[1]);
    let distance = after[0].distance(after[1]);
    let factor = if old_distance > 0. && distance > 0. {
        distance / old_distance
    } else {
        1.
    };
    (
        Navigation::Pinch {
            factor,
            pan: midpoint(after) - old_midpoint,
        },
        old_midpoint,
    )
}

#[cfg(test)]
mod tests;
