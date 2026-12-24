//! The drawing as a read-only editor shows it: panned and zoomed, never edited.
use super::{Edit, Gesture, MoleculeCanvas, Navigation, State};
use iced::widget::canvas::{self, Action, Geometry};
use iced::{Event, Rectangle, Renderer, Theme, Vector, keyboard, mouse, window};

/// Draws as the editor does. Its input only moves the camera, and it never
/// tells the drawing where the pointer is, so nothing lights up as editable.
pub struct Viewer<'a>(pub MoleculeCanvas<'a>);

impl canvas::Program<Edit> for Viewer<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Edit>> {
        match event {
            Event::Touch(event) => self.0.viewer_touch(state, *event, bounds),
            Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left | mouse::Button::Middle,
            )) => {
                let last = cursor.position_over(bounds)?;
                state.gesture = Some(Gesture::Pan { last });
                Some(Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(Gesture::Pan { last }) = &mut state.gesture else {
                    return None;
                };
                let delta = *position - *last;
                *last = *position;
                Some(pan(delta))
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => {
                state.gesture.take().map(|_| Action::capture())
            }
            // Scrolls and pinches as in the editor.
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                self.0.handle_event(state, event, bounds, cursor)
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
                None
            }
            Event::Window(window::Event::Unfocused) => {
                state.reset_pointer();
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        self.0.draw(state, renderer, theme, bounds, cursor)
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.gesture.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

/// Move the drawing with the pointer. In screen pixels, so moves batched in
/// one frame add up at the app's current zoom.
pub(super) fn pan(delta: Vector) -> Action<Edit> {
    Action::publish(Edit::Navigate(Navigation::Pan(delta), Vector::ZERO)).and_capture()
}

#[cfg(test)]
mod tests {
    use super::super::tests::chain_canvas;
    use super::*;
    use iced::widget::canvas::Program as _;
    use iced::{Point, touch};
    use reshiki::{chains::ChainMode, document::Document};

    const BOUNDS: Rectangle = Rectangle {
        x: 10.,
        y: 20.,
        width: 400.,
        height: 300.,
    };

    fn molecule() -> Document {
        let mut doc = Document::default();
        doc.add_atom("N", reshiki::document::Point::default());
        doc
    }

    /// What `events` publish, each with the cursor at `at`.
    fn edits(
        doc: &Document,
        state: &mut State,
        events: impl IntoIterator<Item = Event>,
        at: Point,
    ) -> Vec<Edit> {
        let viewer = Viewer(chain_canvas(doc, ChainMode::Straight));
        events
            .into_iter()
            .filter_map(|event| {
                viewer
                    .update(state, &event, BOUNDS, mouse::Cursor::Available(at))
                    .and_then(|action| action.into_inner().0)
            })
            .collect()
    }

    /// The pans in `edits`, or none if anything else was published.
    fn pans(edits: &[Edit]) -> Option<Vec<Vector>> {
        edits
            .iter()
            .map(|edit| match edit {
                Edit::Navigate(Navigation::Pan(delta), _) => Some(*delta),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn left_drag_pans_whatever_tool_is_armed() {
        let doc = molecule();
        let mut state = State::default();
        let at = Point::new(210., 170.);
        let moved = at + Vector::new(12., -7.);
        let events = [
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::CursorMoved { position: moved }),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
        ];
        let edits = edits(&doc, &mut state, events, at);
        assert_eq!(pans(&edits), Some(vec![Vector::new(12., -7.)]));
        assert!(state.gesture.is_none());
    }

    #[test]
    fn clicks_keys_and_hovering_publish_nothing() {
        let doc = molecule();
        let mut state = State::default();
        let at = Point::new(210., 170.);
        let press = |button| Event::Mouse(mouse::Event::ButtonPressed(button));
        let release = |button| Event::Mouse(mouse::Event::ButtonReleased(button));
        let key = keyboard::Key::Named(keyboard::key::Named::Delete);
        let events = [
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            press(mouse::Button::Left),
            release(mouse::Button::Left),
            press(mouse::Button::Left),
            release(mouse::Button::Left),
            press(mouse::Button::Right),
            release(mouse::Button::Right),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Delete),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            }),
        ];
        assert!(edits(&doc, &mut state, events, at).is_empty());
    }

    #[test]
    fn wheel_moves_only_the_camera() {
        let doc = molecule();
        let delta = mouse::ScrollDelta::Pixels { x: 0., y: 30. };
        let wheel = Event::Mouse(mouse::Event::WheelScrolled { delta });
        let edits = edits(&doc, &mut State::default(), [wheel], Point::new(210., 170.));
        assert_eq!(edits.len(), 1);
        assert!(edits.iter().all(Edit::is_camera));
    }

    #[test]
    fn one_finger_pans_and_a_tap_does_nothing() {
        let doc = molecule();
        let mut state = State::default();
        let (id, at) = (touch::Finger(1), Point::new(210., 170.));
        let pressed = Event::Touch(touch::Event::FingerPressed { id, position: at });
        let lifted = |position| Event::Touch(touch::Event::FingerLifted { id, position });
        assert!(edits(&doc, &mut state, [pressed.clone(), lifted(at)], at).is_empty());
        let position = at + Vector::new(3., 40.);
        let moved = Event::Touch(touch::Event::FingerMoved { id, position });
        let edits = edits(&doc, &mut state, [pressed, moved, lifted(position)], at);
        assert_eq!(pans(&edits), Some(vec![Vector::new(3., 40.)]));
        assert!(!state.touch.down());
    }
}
