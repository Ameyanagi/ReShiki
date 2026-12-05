//! Direct selection with a delayed flyout and an explicit corner target.
use super::{Message, icons::Glyph, icons::Icon, palettes};
use crate::canvas::Tool;
use iced::time::Instant;
use iced::widget::canvas::{self, Action, Geometry, Path, Stroke};
use iced::{Event, Point, Rectangle, Renderer, Theme, Vector, mouse};
use std::time::Duration;

const HOLD: Duration = Duration::from_millis(450);

pub(super) struct ToolButton {
    pub tool: Tool,
    pub icon: Icon,
    pub active: bool,
    pub opens_on_click: bool,
}
#[derive(Default)]
pub(super) struct State {
    pressed: Option<Instant>,
    expanded: bool,
}
impl canvas::Program<Message> for ToolButton {
    type State = State;
    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let family = palettes::family(self.tool);
        let inside = cursor.is_over(bounds);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if inside => {
                state.expanded = false;
                let corner = cursor
                    .position_in(bounds)
                    .is_some_and(|p| p.x >= bounds.width - 12. && p.y >= bounds.height - 12.);
                if family.is_some() && (corner || self.opens_on_click) {
                    state.expanded = true;
                    return Some(
                        Action::publish(Message::Palette(palettes::Action::Open(self.tool)))
                            .and_capture(),
                    );
                }
                state.pressed = Some(Instant::now());
                Some(Action::request_redraw().and_capture())
            }
            Event::Window(iced::window::Event::RedrawRequested(now))
                if family.is_some() && state.pressed.is_some() =>
            {
                let deadline = state.pressed? + HOLD;
                if *now >= deadline && inside {
                    state.pressed = None;
                    state.expanded = true;
                    Some(Action::publish(Message::Palette(palettes::Action::Open(
                        self.tool,
                    ))))
                } else {
                    Some(Action::request_redraw_at(deadline))
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed = state.pressed.take().is_some();
                if state.expanded {
                    state.expanded = false;
                    return Some(Action::capture());
                }
                if pressed && inside {
                    Some(Action::publish(Message::Tool(self.tool)).and_capture())
                } else if pressed {
                    Some(Action::request_redraw())
                } else {
                    None
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
                if inside && family.is_some() =>
            {
                state.pressed = None;
                Some(
                    Action::publish(Message::Palette(palettes::Action::Open(self.tool)))
                        .and_capture(),
                )
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if !inside => {
                state.pressed = None;
                Some(Action::request_redraw())
            }
            Event::Window(iced::window::Event::Unfocused)
            | Event::Mouse(mouse::Event::CursorLeft)
            | Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) => {
                *state = State::default();
                Some(Action::request_redraw())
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
        let mut frame =
            crate::canvas::layered::Frame::new(renderer, bounds.size()).with_theme(theme);
        let hovered = cursor.is_over(bounds);
        let colors = crate::appearance::panel_colors(theme);
        let ink = |color| crate::appearance::themed(theme, color);
        if self.active || hovered || state.pressed.is_some() {
            let path = Path::rounded_rectangle(
                Point::new(0.5, 0.5),
                iced::Size::new(bounds.width - 1., bounds.height - 1.),
                5.0.into(),
            );
            frame.fill(
                &path,
                ink(if self.active {
                    colors.selection
                } else {
                    colors.hover
                }),
            );
            if self.active {
                frame.stroke(
                    &path,
                    Stroke::default().with_width(1.).with_color(ink(
                        crate::appearance::focus_border(theme, colors.selection),
                    )),
                );
            }
        }
        // Center the 24 px glyph; the flyout corner sits 3 px inside.
        let inset = Vector::new(bounds.width - 24., bounds.height - 24.) * 0.5;
        frame.translate(inset);
        Glyph(self.icon, true).paint(&mut frame, theme);
        frame.translate(-inset);
        if palettes::family(self.tool).is_some() {
            let (right, bottom) = (bounds.width - 3., bounds.height - 3.);
            let triangle = Path::new(|p| {
                p.move_to(Point::new(right - 4., bottom));
                p.line_to(Point::new(right, bottom - 4.));
                p.line_to(Point::new(right, bottom));
                p.close();
            });
            frame.fill(&triangle, ink(theme.palette().text));
        }
        frame.finish()
    }
    fn mouse_interaction(
        &self,
        _: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests;
