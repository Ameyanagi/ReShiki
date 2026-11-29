//! The inspector's leading edge captures a drag across both sides of the divider.
use crate::app::Message;
use iced::widget::canvas::{self, Action, Geometry, Program};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, mouse, window};

pub(super) fn handle(width: f32) -> Element<'static, Message> {
    canvas::Canvas::new(Divider(width))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

struct Divider(f32);

impl Divider {
    fn edge(&self, bounds: Rectangle) -> Rectangle {
        Rectangle {
            x: bounds.x + bounds.width - self.0 - 3.,
            width: 6.,
            ..bounds
        }
    }
}

impl Program<Message> for Divider {
    // The screen coordinate of the press and the panel width at that point.
    type State = Option<(f32, f32)>;

    fn update(
        &self,
        drag: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if cursor.is_over(self.edge(bounds)) =>
            {
                *drag = Some((cursor.position()?.x, self.0));
                Some(Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let (start, width) = (*drag)?;
                Some(
                    Action::publish(Message::ResizeInspector(width + start - position.x))
                        .and_capture(),
                )
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if drag.take().is_some() =>
            {
                Some(Action::capture())
            }
            Event::Window(window::Event::Unfocused) => {
                *drag = None;
                None
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        drag: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if drag.is_some() || cursor.is_over(self.edge(bounds)) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        drag: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        if drag.is_none() && !cursor.is_over(self.edge(bounds)) {
            return Vec::new();
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.fill_rectangle(
            Point::new(bounds.width - self.0 - 1., 0.),
            Size::new(2., bounds.height),
            theme.palette().primary,
        );
        vec![frame.into_geometry()]
    }
}
