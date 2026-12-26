//! Isolate inspector focus, presses, menus and queued actions by Studio tab.
//! Iced otherwise reuses widgets at the same position in a different tab.
use super::Action;
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
    widget::{Operation, Tree, tree},
};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

pub(super) fn for_tab(scope: (u64, u64), content: Element<'_, Action>) -> Element<'_, Action> {
    // Widget state belongs to the document. A queued edit also belongs
    // to this visit, even if the user has already switched back.
    Element::new(Inspector {
        owner: scope.0,
        content,
    })
    .map(move |action| match action {
        Action::CellInput(..) | Action::MlipInput(..) | Action::ResultInput(..) => action,
        _ => Action::CellInput(scope, Box::new(action)),
    })
}

struct Inspector<'a> {
    owner: u64,
    content: Element<'a, Action>,
}
struct Owner(u64);

#[allow(clippy::indexing_slicing)] // The widget tree holds exactly one child.
impl Widget<Action, Theme, Renderer> for Inspector<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Owner>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Owner(self.owner))
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        let owner = tree.state.downcast_mut::<Owner>();
        if owner.0 != self.owner {
            owner.0 = self.owner;
            tree.children = self.children();
        } else {
            tree.children[0].diff(&self.content);
        }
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
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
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
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Action, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
