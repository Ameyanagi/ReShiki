//! A list of buttons one finger can scroll. Iced's button takes the press, so
//! a swipe starting on one never reaches the scrollable around it. Here the
//! buttons hear of a finger only once it lifts without having moved away.
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, mouse, renderer,
    widget::{Operation, Tree, tree},
};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, touch};

/// How far a finger can wander and still tap, as on the drawing.
const SLOP: f32 = 10.;

pub(super) fn list<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    iced::widget::scrollable(Element::new(Taps(content.into()))).into()
}

struct Taps<'a, Message>(Element<'a, Message>);

/// The finger that may still tap: where it went down in the window, and the
/// cursor the buttons would have seen then.
#[derive(Default)]
struct State(Option<(touch::Finger, Point, mouse::Cursor)>);

#[allow(clippy::indexing_slicing)] // The widget tree holds exactly one child.
impl<Message> Widget<Message, Theme, Renderer> for Taps<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.0));
    }
    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.0.as_widget().size_hint()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.0
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.0
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let State(tap) = tree.state.downcast_mut::<State>();
        let content = self.0.as_widget_mut();
        let child = &mut tree.children[0];
        match event {
            // A press elsewhere, which has no position here, still takes the
            // keyboard focus from these buttons.
            Event::Touch(touch::Event::FingerPressed { id, position })
                if cursor.position().is_some() =>
            {
                // A second finger ends the tap.
                *tap = tap.is_none().then_some((*id, *position, cursor));
            }
            Event::Touch(touch::Event::FingerMoved { id, position }) => {
                if tap.is_some_and(|(finger, from, _)| {
                    finger == *id && from.distance(*position) > SLOP
                }) {
                    *tap = None;
                }
            }
            Event::Touch(touch::Event::FingerLifted { id, position: end }) => {
                // The last move may arrive only as the lift's position.
                let Some((_, position, cursor)) = tap
                    .take_if(|(finger, ..)| *finger == *id)
                    .filter(|(_, from, _)| from.distance(*end) <= SLOP)
                else {
                    return;
                };
                let press = Event::Touch(touch::Event::FingerPressed { id: *id, position });
                for event in [&press, event] {
                    // The button captures the press, and a captured shell
                    // would keep the lift from it.
                    let mut messages = Vec::new();
                    let mut step = Shell::new(&mut messages);
                    content.update(
                        child, event, layout, cursor, renderer, clipboard, &mut step, viewport,
                    );
                    shell.merge(step, std::convert::identity);
                }
            }
            _ => {
                if matches!(event, Event::Touch(touch::Event::FingerLost { .. })) {
                    *tap = None;
                }
                content.update(
                    child, event, layout, cursor, renderer, clipboard, shell, viewport,
                );
            }
        }
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.0.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.0
            .as_widget()
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
}
