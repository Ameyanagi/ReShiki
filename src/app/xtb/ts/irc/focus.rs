//! Arrow-key stepping belongs to the focused path, and the 3D box's keys to
//! the focused box, never a document shortcut.
use crate::app::Message;
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, mouse, renderer,
    widget::{Id, Operation, Tree, operation::Focusable, tree},
};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, keyboard, touch};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

pub(crate) fn scope<'a>(
    id: impl Into<String>,
    paused: bool,
    step: fn(i32) -> Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Scope {
        id: id.into(),
        owner: 0,
        keys: Keys::Steps { paused, step },
        content: content.into(),
    })
}

/// A focusable picture, named `name` for screen readers, whose keys `keys`
/// turns into messages. Its focus belongs to `owner` (a document tab and
/// what the box shows): another owner in the same place starts unfocused.
/// `shown` hears whether the box is in view whenever that changes.
pub(crate) fn keys<'a>(
    id: impl Into<String>,
    name: String,
    owner: u64,
    keys: fn(&Event) -> Option<Message>,
    shown: fn(bool) -> Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::new(Scope {
        id: id.into(),
        owner,
        keys: Keys::Map { keys, name, shown },
        content: content.into(),
    })
}

enum Keys {
    /// Left and Right step the paused path.
    Steps {
        paused: bool,
        step: fn(i32) -> Message,
    },
    Map {
        keys: fn(&Event) -> Option<Message>,
        name: String,
        shown: fn(bool) -> Message,
    },
}

struct Scope<'a> {
    id: String,
    owner: u64,
    keys: Keys,
    content: Element<'a, Message>,
}

/// A scope's focus, for whom it holds, and whether its box was last in view.
#[derive(Default)]
struct Held {
    owner: u64,
    focus: Focus,
    shown: Option<bool>,
}

#[derive(Clone, Default)]
struct Focus(Arc<AtomicBool>);
impl Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.0.load(Relaxed)
    }
    fn focus(&mut self) {
        self.0.store(true, Relaxed);
    }
    fn unfocus(&mut self) {
        self.0.store(false, Relaxed);
    }
}

#[derive(Clone, Default)]
pub(in crate::app) struct Timelines(Vec<Focus>);

impl Timelines {
    pub(in crate::app) fn clear(&self, shell: &mut Shell<'_, Message>) {
        for focus in &self.0 {
            if focus.0.swap(false, Relaxed) {
                shell.request_redraw();
            }
        }
    }
}

impl Operation for Timelines {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        visit(self);
    }

    fn custom(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn std::any::Any) {
        if let Some(focus) = state
            .downcast_ref::<Focus>()
            .filter(|focus| focus.is_focused())
        {
            self.0.push(focus.clone());
        }
    }
}

pub(in crate::app) fn pointer_press(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. })
    )
}

pub(in crate::app) fn step_direction(event: &Event) -> Option<i32> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    if !modifiers.is_empty() {
        return None;
    }
    match key {
        keyboard::Key::Named(keyboard::key::Named::ArrowLeft) => Some(-1),
        keyboard::Key::Named(keyboard::key::Named::ArrowRight) => Some(1),
        _ => None,
    }
}

#[allow(clippy::indexing_slicing)] // The widget tree holds exactly one child.
impl Widget<Message, Theme, Renderer> for Scope<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Held>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Held {
            owner: self.owner,
            ..Held::default()
        })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        // Iced keeps a widget's state in the same place across tabs: a box
        // for another drawing or another view starts unfocused, and its
        // pointer starts over (a click there is no double-click).
        let held = tree.state.downcast_mut::<Held>();
        if held.owner != self.owner {
            *held = Held {
                owner: self.owner,
                ..Held::default()
            };
            tree.children = self.children();
            return;
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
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
        let id = Id::from(self.id.clone());
        let focus = &mut tree.state.downcast_mut::<Held>().focus;
        operation.custom(Some(&id), layout.bounds(), focus);
        operation.custom(
            Some(&id),
            layout.bounds(),
            &mut reshiki::accessibility::ButtonFocus,
        );
        // The box itself is the screen reader's node: its name, its focus
        // and a Focus action, all on the control that takes the keys.
        if let Keys::Map { name, .. } = &self.keys {
            operation.custom(
                Some(&id),
                layout.bounds(),
                &mut reshiki::accessibility::Node {
                    id: self.id.clone(),
                    name: name.clone(),
                    role: reshiki::accessibility::Role::FocusImage,
                    enabled: true,
                    focused: focus.is_focused(),
                    checked: None,
                    expanded: None,
                    value: None,
                    bounds: layout.bounds(),
                    visible_bounds: Some(layout.bounds()),
                },
            );
        }
        operation.focusable(Some(&id), layout.bounds(), focus);
        self.content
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
        let held = tree.state.downcast_mut::<Held>();
        // Whether the box is in view, told once per change: a box scrolled
        // out of the dock needs no ticks.
        if let (Keys::Map { shown, .. }, Event::Window(iced::window::Event::RedrawRequested(_))) =
            (&self.keys, event)
        {
            let now = viewport.intersects(&layout.bounds());
            if held.shown.replace(now) != Some(now) {
                shell.publish(shown(now));
            }
        }
        let focus = &mut held.focus;
        let pressed = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => cursor.position(),
            Event::Touch(touch::Event::FingerPressed { position, .. }) => Some(*position),
            _ => None,
        };
        if pointer_press(event) {
            let inside = !shell.is_event_captured()
                && pressed.is_some_and(|point| {
                    layout.bounds().contains(point) && viewport.contains(point)
                });
            if focus.0.swap(inside, Relaxed) != inside {
                shell.request_redraw();
            }
        }
        if focus.is_focused() && !shell.is_event_captured() {
            let message = match self.keys {
                Keys::Steps { paused, step } => {
                    step_direction(event).map(|direction| paused.then(|| step(direction)))
                }
                Keys::Map { keys, .. } => keys(event).map(Some),
            };
            if let Some(message) = message {
                if let Some(message) = message {
                    shell.publish(message);
                }
                shell.capture_event();
                return;
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if tree.state.downcast_ref::<Held>().focus.is_focused() {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: iced::Border {
                        color: theme.extended_palette().primary.base.color.scale_alpha(0.5),
                        width: 1.,
                        radius: 4.into(),
                    },
                    ..Default::default()
                },
                iced::Color::TRANSPARENT,
            );
        }
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
