//! Cursor motion: advance the active gesture, otherwise report hover.

use crate::canvas::hit::{SelectionTarget, bond_text_at};
use crate::canvas::pick::CLICK_SLOP_PX;
use crate::canvas::{Edit, Gesture, MoleculeCanvas, State, Tool};
use iced::widget::canvas::Action;
use iced::{Point, Rectangle, Vector};
use reshiki::chains;

impl MoleculeCanvas<'_> {
    pub(super) fn cursor_moved(
        &self,
        state: &mut State,
        point: Option<Point>,
        bounds: Rectangle,
        inside: bool,
        was_inside: bool,
        pointer_moved: bool,
    ) -> Option<Action<Edit>> {
        if matches!(
            state.gesture,
            Some(Gesture::Select { .. } | Gesture::Lasso { .. })
        ) && let Some((SelectionTarget::Spectrum { .. }, start)) = state.selection_press
            && point.is_none_or(|p| {
                start.distance(Point::new(bounds.x + p.x, bounds.y + p.y)) >= CLICK_SLOP_PX
            })
        {
            state.selection_press = None;
        }
        if let Some(Gesture::Erase { last }) = &mut state.gesture {
            if self.tool != Tool::Erase {
                state.gesture = None;
                return Some(Action::publish(Edit::EraseEnd));
            }
            let p = self.camera.world(point?, bounds);
            let from = *last;
            *last = p;
            return Some(Action::publish(Edit::EraseTo(from, p)).and_capture());
        }
        if let Some(Gesture::Chain {
            start,
            source,
            source_text,
            points,
            snaking,
            pressed,
            dragged,
        }) = &mut state.gesture
        {
            let p = self.camera.world(point?, bounds);
            *dragged |= pressed.distance(p) > 3.0 / self.camera.zoom;
            let bond = self.bond_drawing.unconstrained(state.modifiers.alt());
            *snaking |= crate::platform::control(state.modifiers);
            if *snaking {
                chains::snake(
                    points,
                    p,
                    source.is_some() || source_text.is_some(),
                    bond,
                    self.chain_drawing,
                    state.modifiers.shift(),
                );
            } else {
                *points = chains::straight(
                    *start,
                    p,
                    source.is_some() || source_text.is_some(),
                    bond,
                    self.chain_drawing,
                    state.modifiers.shift(),
                );
            }
        }
        if let Some(Gesture::Turn(turn)) = &mut state.gesture {
            turn.track(point?, state.modifiers.shift());
        }
        if let Some(Gesture::TurnPath(turn)) = &mut state.gesture {
            turn.track(point?, state.modifiers.shift());
        }
        if let Some(Gesture::TurnMo(turn)) = &mut state.gesture {
            turn.track(point?, state.modifiers.shift());
        }
        if let Some(Gesture::ScrubPath { id }) = state.gesture {
            return Some(
                self.scrub_path_animation(id, point?, bounds)
                    .unwrap_or_else(|| Action::request_redraw().and_capture()),
            );
        }
        if let Some(Gesture::Transform(drag)) = &mut state.gesture {
            drag.track_pointer(self.camera.world(point?, bounds), self.camera.zoom);
        }
        if let Some(Gesture::Lasso { points }) = &mut state.gesture {
            let p = self.camera.world(point?, bounds);
            if points
                .last()
                .is_none_or(|last| last.distance(p) > 2.0 / self.camera.zoom)
            {
                points.push(p);
            }
        }
        if let Some(Gesture::Pan { last }) = &mut state.gesture {
            let p = point?;
            let delta = p - *last;
            *last = p;
            return Some(
                Action::publish(Edit::Pan(
                    delta.x / self.camera.zoom,
                    delta.y / self.camera.zoom,
                ))
                .and_capture(),
            );
        }
        if state.gesture.is_some() {
            if let Some(Gesture::Draw { text, .. }) = state.gesture {
                let hover = point
                    .filter(|_| inside && self.tool.bonds_from_text())
                    .map(|p| self.camera.world(p, bounds));
                let caption = hover
                    .and_then(|p| bond_text_at(self.doc, p, self.camera.world_len(12.)))
                    .filter(|id| Some(*id) != text);
                if caption != state.bond_text_hover {
                    state.bond_text_hover = caption;
                    return Some(
                        Action::publish(Edit::Hover(hover.filter(|_| caption.is_some())))
                            .and_capture(),
                    );
                }
            }
            // A drag only changes its canvas preview. Avoid rebuilding and laying
            // out the whole application for every intermediate pointer event.
            return Some(Action::request_redraw().and_capture());
        }
        if inside || was_inside || state.hovering {
            if self.keyboard_target.is_some() && !pointer_moved {
                return Some(Action::request_redraw());
            }
            let hover = if inside && state.gesture.is_none() {
                point.map(|p| Vector::new(p.x - bounds.width / 2., p.y - bounds.height / 2.))
            } else {
                None
            };
            state.hovering = hover.is_some();
            Some(Action::publish(Edit::PointerHover(hover)))
        } else {
            None
        }
    }
}
