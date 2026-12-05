//! A menu or panel anchored to a toolbar button, drawn over the surrounding
//! rows so that nothing moves. A click outside or Escape dismisses it.
use super::Message;
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
    widget::{Operation, Tree},
};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, keyboard};

const GAP: f32 = 4.;
const MARGIN: f32 = 6.;

#[cfg(test)]
mod tests;

pub struct Popover<'a> {
    anchor: Element<'a, Message>,
    popup: Option<Element<'a, Message>>,
    close: Message,
    escape: Message,
    keys: fn(&keyboard::Key) -> Option<Message>,
    fit_anchor: bool,
    align_end: bool,
    capture_plain_keys: bool,
    passive: bool,
}

/// `popup` is shown while it is Some; `close` is sent for a click outside it.
/// Wrap it with `Element::new`: a `From` conversion into `Element<'_, Message>`
/// stops rustc from reporting `Message` variants that are never constructed.
pub fn popover<'a>(
    anchor: impl Into<Element<'a, Message>>,
    popup: Option<Element<'a, Message>>,
    close: Message,
) -> Popover<'a> {
    Popover {
        anchor: anchor.into(),
        popup,
        escape: close.clone(),
        close,
        keys: |_| None,
        fit_anchor: false,
        align_end: false,
        capture_plain_keys: false,
        passive: false,
    }
}
impl Popover<'_> {
    /// An inline hint may extend beyond its row without owning the pointer or keys.
    pub fn passive(mut self) -> Self {
        self.passive = true;
        self
    }

    pub fn on_escape(mut self, message: Message) -> Self {
        self.escape = message;
        self
    }
    /// Makes the popup as wide as its anchor, like a drop-down list.
    pub fn fit_anchor(mut self) -> Self {
        self.fit_anchor = true;
        self
    }
    /// Lines the popup up with the anchor's right edge instead of its left.
    pub fn align_end(mut self) -> Self {
        self.align_end = true;
        self
    }
    /// Keys the popup handles when none of its widgets does.
    pub fn keys(mut self, keys: fn(&keyboard::Key) -> Option<Message>) -> Self {
        self.keys = keys;
        self
    }
    /// Keep unhandled drawing hotkeys in the popup while allowing app commands.
    pub fn capture_plain_keys(mut self) -> Self {
        self.capture_plain_keys = true;
        self
    }
}

impl Widget<Message, Theme, Renderer> for Popover<'_> {
    fn children(&self) -> Vec<Tree> {
        std::iter::once(&self.anchor)
            .chain(&self.popup)
            .map(Tree::new)
            .collect()
    }
    fn diff(&self, tree: &mut Tree) {
        let children: Vec<_> = std::iter::once(&self.anchor)
            .chain(&self.popup)
            .map(Element::as_widget)
            .collect();
        tree.diff_children(&children);
    }
    fn size(&self) -> Size<Length> {
        self.anchor.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.anchor.as_widget().size_hint()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Some(anchor) = tree.children.first_mut() else {
            return layout::Node::default();
        };
        self.anchor.as_widget_mut().layout(anchor, renderer, limits)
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
        if let Some(anchor) = tree.children.first() {
            self.anchor
                .as_widget()
                .draw(anchor, renderer, theme, style, layout, cursor, viewport);
        }
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(anchor) = tree.children.first_mut() {
            self.anchor
                .as_widget_mut()
                .operate(anchor, layout, renderer, operation);
        }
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
        if let Some(anchor) = tree.children.first_mut() {
            self.anchor.as_widget_mut().update(
                anchor, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        tree.children
            .first()
            .map_or_else(Default::default, |anchor| {
                self.anchor
                    .as_widget()
                    .mouse_interaction(anchor, layout, cursor, viewport, renderer)
            })
    }
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let mut children = tree.children.iter_mut();
        let anchor = children.next()?;
        let (Some(popup), Some(tree)) = (self.popup.as_mut(), children.next()) else {
            return self.anchor.as_widget_mut().overlay(
                anchor,
                layout,
                renderer,
                viewport,
                translation,
            );
        };
        // Open: the popup replaces the anchor's tooltip, which would cover it.
        Some(overlay::Element::new(Box::new(Popup {
            popup,
            tree,
            anchor: layout.bounds() + translation,
            close: &self.close,
            escape: &self.escape,
            keys: self.keys,
            fit_anchor: self.fit_anchor,
            align_end: self.align_end,
            capture_plain_keys: self.capture_plain_keys,
            passive: self.passive,
        })))
    }
}

struct Popup<'a, 'b> {
    popup: &'b mut Element<'a, Message>,
    tree: &'b mut Tree,
    anchor: Rectangle,
    close: &'b Message,
    escape: &'b Message,
    keys: fn(&keyboard::Key) -> Option<Message>,
    fit_anchor: bool,
    align_end: bool,
    capture_plain_keys: bool,
    passive: bool,
}

impl overlay::Overlay<Message, Theme, Renderer> for Popup<'_, '_> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        let width = (bounds.width - 2. * MARGIN).max(0.);
        let (min, max) = if self.fit_anchor {
            let width = self.anchor.width.min(width);
            (width, width)
        } else {
            (0., width)
        };
        let limits = layout::Limits::new(
            Size::new(min, 0.),
            Size::new(max, (bounds.height - 2. * MARGIN).max(0.)),
        );
        // Measure the actual popup before choosing a side. Constraining it to
        // the space below first can clip fixed-height menu rows even though
        // the complete menu fits above its anchor.
        let node = self
            .popup
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let below = self.anchor.y + self.anchor.height + GAP;
        let above = self.anchor.y - GAP - node.size().height;
        let bottom = bounds.height - MARGIN;
        let top = if below >= MARGIN && below + node.size().height <= bottom {
            below
        } else if above >= MARGIN && above + node.size().height <= bottom {
            above
        } else {
            // Neither side alone fits: keep the viewport-sized popup visible.
            // Content taller than the viewport still needs its own scrolling.
            below
                .min(bounds.height - node.size().height - MARGIN)
                .max(MARGIN)
        };
        let x = if self.align_end {
            self.anchor.x + self.anchor.width - node.size().width
        } else {
            self.anchor.x
        };
        let x = x.min(bounds.width - node.size().width - MARGIN).max(MARGIN);
        node.move_to(Point::new(x, top))
    }
    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.popup.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }
    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.popup
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }
    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        if self.passive {
            return;
        }
        // Escape closes even while a field inside has focus.
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            ..
        }) = event
        {
            shell.publish(self.escape.clone());
            shell.capture_event();
            return;
        }
        let bounds = layout.bounds();
        self.popup.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds,
        );
        if shell.is_event_captured() {
            return;
        }
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                if let Some(message) = (self.keys)(key) {
                    shell.publish(message);
                    shell.capture_event();
                } else if self.capture_plain_keys && !modifiers.command() {
                    shell.capture_event();
                }
            }
            // The click only dismisses; the drawing below must not act on it.
            Event::Mouse(mouse::Event::ButtonPressed(_))
                if cursor.position().is_some_and(|p| !bounds.contains(p)) =>
            {
                shell.publish(self.close.clone());
                shell.capture_event();
            }
            // The popup is opaque: the canvas tracks the pointer itself, so it
            // would act on presses and scrolling over the popup's bare areas.
            Event::Mouse(
                mouse::Event::ButtonPressed(_)
                | mouse::Event::ButtonReleased(_)
                | mouse::Event::WheelScrolled { .. },
            ) if cursor.is_over(bounds) => shell.capture_event(),
            _ => {}
        }
    }
    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.passive || !cursor.is_over(layout.bounds()) {
            return mouse::Interaction::None;
        }
        // Anything but None hides the pointer from the widgets below.
        match self.popup.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        ) {
            mouse::Interaction::None => mouse::Interaction::Idle,
            interaction => interaction,
        }
    }
    fn overlay<'c>(
        &'c mut self,
        layout: Layout<'c>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'c, Message, Theme, Renderer>> {
        let bounds = layout.bounds();
        self.popup
            .as_widget_mut()
            .overlay(self.tree, layout, renderer, &bounds, Vector::ZERO)
    }
}

/// A focusable selector with the same field chrome as the existing pick lists.
/// Its app-owned popup choices share real mouse, keyboard and native actions.
/// A caller that disables it (`on_press_maybe(None)`) gets muted text.
pub(super) fn choice_anchor(
    id: &'static str,
    name: String,
    label: String,
    size: f32,
    padding: impl Into<iced::Padding>,
    open: bool,
    message: Message,
) -> reshiki::accessibility::Button<'static, Message> {
    reshiki::accessibility::button(
        id,
        name,
        iced::widget::row![
            iced::widget::text(label).size(size).width(Length::Fill),
            super::workspace::caret(9.)
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center),
    )
    .padding(padding)
    .width(Length::Fill)
    .expanded(open)
    .on_press(message)
    .style(move |theme, status| {
        let hovered = matches!(
            status,
            iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
        );
        let field = crate::appearance::dropdown(
            theme,
            if open {
                iced::widget::pick_list::Status::Opened {
                    is_hovered: hovered,
                }
            } else if hovered {
                iced::widget::pick_list::Status::Hovered
            } else {
                iced::widget::pick_list::Status::Active
            },
        );
        iced::widget::button::Style {
            background: Some(field.background),
            text_color: if status == iced::widget::button::Status::Disabled {
                crate::appearance::panel_colors(theme).disabled
            } else {
                field.text_color
            },
            border: field.border,
            ..Default::default()
        }
    })
}
