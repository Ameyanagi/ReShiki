use super::Message;
use super::animation::focus::{Timelines, pointer_press, step_direction};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
    widget::{
        Id, Operation, Tree,
        operation::{Focusable, TextInput},
        tree,
    },
};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, keyboard};

/// Route file commands before text inputs see them. A subscription runs after
/// widgets and cannot prevent a command's character from entering a field.
///
/// Text fields, including those in overlays, follow one rule: Command
/// shortcuts never type their letter; Enter applies a field and leaves it, so
/// Undo and Redo then act on the drawing; while a field is focused, Undo and
/// Redo do nothing, and arrow keys remain in the text field.
/// Keys a modal dialog (Help or the command palette) takes before its
/// search field.
pub type ModalKeys = fn(&keyboard::Key, keyboard::Modifiers) -> Option<Message>;

pub fn wrap(
    content: Element<'_, Message>,
    modal: Option<ModalKeys>,
    leftover: Option<ModalKeys>,
    image_open: bool,
    updates_open: bool,
    atom_text_open: bool,
    escape_first: bool,
) -> Element<'_, Message> {
    Element::new(FileShortcuts {
        content,
        modal,
        leftover,
        image_open,
        updates_open,
        atom_text_open,
        escape_first,
    })
}

struct FileShortcuts<'a> {
    content: Element<'a, Message>,
    modal: Option<ModalKeys>,
    /// Keys of the modal dialog that none of its widgets took.
    leftover: Option<ModalKeys>,
    image_open: bool,
    updates_open: bool,
    atom_text_open: bool,
    escape_first: bool,
}

impl Widget<Message, Theme, Renderer> for FileShortcuts<'_> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }
    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }
    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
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
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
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
            .operate(tree, layout, renderer, operation);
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
        let shortcut = crate::platform::shortcut_event(event);
        let event = shortcut.as_ref().unwrap_or(event);
        // Do this before dispatch: a sibling or overlay can consume the press
        // before the timeline sees it. An inside press focuses it again.
        if pointer_press(event) || step_direction(event).is_some() {
            let widget = self.content.as_widget_mut();
            let mut timelines = Timelines::default();
            widget.operate(tree, layout, renderer, &mut timelines);
            if pointer_press(event) {
                timelines.clear(shell);
            } else {
                let mut fields = Fields::default();
                widget.operate(tree, layout, renderer, &mut fields);
                if fields.focused {
                    timelines.clear(shell);
                }
            }
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            repeat: true,
            ..
        }) = event
            && super::command_palette::is_shortcut(key, *modifiers)
        {
            shell.capture_event();
            return;
        }
        // The Updates focus scope owns Tab, Enter and Space. Keep other keys
        // away from file routing and the focused editor behind the dialog.
        if self.updates_open
            && matches!(event, Event::Keyboard(_) | Event::InputMethod(_))
            && !activation_event(event)
        {
            if matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Escape),
                    ..
                })
            ) {
                shell.publish(Message::Updates(super::updates::Action::Show(false)));
            }
            shell.capture_event();
            return;
        }
        if self.image_open
            && !activation_event(event)
            && let Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) = event
        {
            if matches!(key, keyboard::Key::Named(keyboard::key::Named::Escape)) {
                shell.publish(Message::Assistant(super::assistant::Action::ViewImage(
                    None,
                )));
            }
            shell.capture_event();
            return;
        }
        // A text input consumes Escape to unfocus itself. The atom-label
        // dialog promises Cancel on the first press, including while typing.
        if self.atom_text_open
            && matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Escape),
                    ..
                })
            )
        {
            shell.publish(Message::AtomText(super::atom_text::Action::Cancel));
            shell.capture_event();
            return;
        }
        // Help and the command palette own the keyboard: closing and row
        // movement first, then the search field and buttons. Nothing reaches
        // file commands or the drawing.
        if let Some(modal_key) = self.modal
            && !self.atom_text_open
            && let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event
        {
            if let Some(message) = modal_key(key, *modifiers) {
                shell.publish(message);
            } else {
                let untyped = without_command_text(event);
                self.content.as_widget_mut().update(
                    tree,
                    untyped.as_ref().unwrap_or(event),
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                if !shell.is_event_captured()
                    && let Some(message) = self.leftover.and_then(|keys| keys(key, *modifiers))
                {
                    shell.publish(message);
                }
            }
            shell.capture_event();
            return;
        }
        // A visible sidebar can handle Escape before its focused field does.
        // Modal dialogs above keep priority.
        if self.escape_first
            && matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Escape),
                    ..
                })
            )
        {
            // Preserve the application's existing menu/dialog cancellation
            // priority before it reaches the inspector.
            shell.publish(Message::Escape);
            shell.capture_event();
            return;
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event
            && let Some(message) = file_message(key, *modifiers)
        {
            shell.publish(message);
            shell.capture_event();
            return;
        }
        let untyped = without_command_text(event);
        let event = untyped.as_ref().unwrap_or(event);
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        if self.updates_open && activation_event(event) {
            // An unfocused dialog control may leave activation unhandled.
            // Capture it here before the drawing's subscription sees it.
            shell.capture_event();
            return;
        }
        if let Some(mut fields) = Fields::after(event, shell.is_event_captured()) {
            self.content
                .as_widget_mut()
                .operate(tree, layout, renderer, &mut fields);
            fields.finish(shell);
        }
        // An ignored key reaches the subscription after every widget
        // message in this batch, including a later release or tab switch.
        // Queue document, selection, clipboard, tool and history shortcuts in
        // the same ordered queue once focused fields have had first say.
        if !shell.is_event_captured()
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }) = event
            && let Some(message) = super::shortcuts::key_message(key, modified_key, *modifiers)
            && ordered_shortcut(&message)
        {
            shell.publish(message);
            shell.capture_event();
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
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        // A popover in the workspace must not float above the modal dialog or
        // receive keys before this wrapper does.
        if self.updates_open {
            return None;
        }
        let mut timelines = Timelines::default();
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, &mut timelines);
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
            .map(|overlay| overlay::Element::new(Box::new(FieldKeys(overlay, timelines))))
    }
}

/// Overlays, such as the color popover, get key presses before the drawing,
/// so their fields follow the same rule here.
struct FieldKeys<'a>(overlay::Element<'a, Message, Theme, Renderer>, Timelines);

impl overlay::Overlay<Message, Theme, Renderer> for FieldKeys<'_> {
    fn layout(&mut self, renderer: &Renderer, bounds: Size) -> layout::Node {
        self.0.as_overlay_mut().layout(renderer, bounds)
    }
    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.0
            .as_overlay()
            .draw(renderer, theme, style, layout, cursor);
    }
    fn operate(&mut self, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        self.0.as_overlay_mut().operate(layout, renderer, operation);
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
        if pointer_press(event) {
            self.1.clear(shell);
        }
        let shortcut = crate::platform::shortcut_event(event);
        let event = shortcut.as_ref().unwrap_or(event);
        let untyped = without_command_text(event);
        let event = untyped.as_ref().unwrap_or(event);
        self.0
            .as_overlay_mut()
            .update(event, layout, cursor, renderer, clipboard, shell);
        if let Some(mut fields) = Fields::after(event, shell.is_event_captured()) {
            self.0
                .as_overlay_mut()
                .operate(layout, renderer, &mut fields);
            fields.finish(shell);
        }
    }
    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.0
            .as_overlay()
            .mouse_interaction(layout, cursor, renderer)
    }
    fn overlay<'a>(
        &'a mut self,
        layout: Layout<'a>,
        renderer: &Renderer,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.0
            .as_overlay_mut()
            .overlay(layout, renderer)
            .map(|overlay| overlay::Element::new(Box::new(FieldKeys(overlay, self.1.clone()))))
    }
    fn index(&self) -> f32 {
        self.0.as_overlay().index()
    }
}

/// A Command key press without the character that macOS reports for it, which
/// a focused field would otherwise insert (⌘Z typing "z"). Elsewhere Ctrl
/// reports control characters, and Ctrl+Alt may be AltGr typing a character.
/// A browser on a Mac also reports it for ⌃, the logo key there (see
/// platform.rs).
fn without_command_text(event: &Event) -> Option<Event> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modified_key,
        physical_key,
        location,
        modifiers,
        text: Some(_),
        repeat,
    }) = event
    else {
        return None;
    };
    let command = if cfg!(target_os = "macos") {
        modifiers.logo()
    } else {
        modifiers.control() && !modifiers.alt()
            || cfg!(target_arch = "wasm32") && crate::platform::mac() && modifiers.logo()
    };
    command.then(|| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: modified_key.clone(),
            physical_key: *physical_key,
            location: *location,
            modifiers: *modifiers,
            text: None,
            repeat: *repeat,
        })
    })
}

/// Shortcuts that change the document, selection, clipboard, active tool or
/// history must share one ordered queue with pointer releases and tab shortcuts
/// so earlier keys (like Select All or an edit) cannot run after a later Delete
/// or Undo in the same input batch.
fn ordered_shortcut(message: &Message) -> bool {
    matches!(
        message,
        Message::Undo
            | Message::Redo
            | Message::SelectAll
            | Message::InvertSelection
            | Message::Escape
            | Message::Tool(_)
            | Message::ContextKey(_)
            | Message::Delete
            | Message::Group
            | Message::Ungroup
            | Message::Arrange(_)
            | Message::BondDepth(_)
            | Message::AromaticDisplay
            | Message::Cleanup(_)
            | Message::Transform(_)
            | Message::Copy(_)
            | Message::CopyImage
            | Message::Paste
            | Message::Shortcut(
                super::shortcuts::Action::DeleteKey
                    | super::shortcuts::Action::Nudge(..)
                    | super::shortcuts::Action::ReactionCopy
                    | super::shortcuts::Action::Join
                    | super::shortcuts::Action::MergeAtoms
                    | super::shortcuts::Action::SelectRing(_)
                    | super::shortcuts::Action::SelectRecent
                    | super::shortcuts::Action::CopyText(_)
            )
    )
}

/// Finds the focused text field after a key press. With `leave`, a focused
/// single-line field loses focus; otherwise a focused field swallows the key.
#[derive(Default)]
struct Fields {
    leave: bool,
    single_line: bool,
    button: bool,
    focused: bool,
}

impl Fields {
    /// Enter that a field applied leaves it. Unhandled Undo, Redo, arrow,
    /// optimization, joining and zoom keys stay in a focused field instead of
    /// changing the drawing or the view.
    fn after(event: &Event, captured: bool) -> Option<Self> {
        let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        }) = event
        else {
            return None;
        };
        if captured {
            matches!(key, keyboard::Key::Named(keyboard::key::Named::Enter)).then(|| Self {
                leave: true,
                ..Self::default()
            })
        } else {
            let message = super::shortcuts::key_message(key, modified_key, *modifiers);
            (matches!(
                key,
                keyboard::Key::Named(
                    keyboard::key::Named::ArrowUp
                        | keyboard::key::Named::ArrowDown
                        | keyboard::key::Named::ArrowLeft
                        | keyboard::key::Named::ArrowRight
                        | keyboard::key::Named::F8
                )
            ) || message.as_ref().is_some_and(|message| {
                (ordered_shortcut(message) && !matches!(message, Message::Escape))
                    || matches!(
                        message,
                        Message::Optimization(super::optimization::Action::Begin)
                            | Message::Xtb(super::xtb::Action::Entry(_))
                            | Message::Zoom(_)
                    )
            }))
            .then(Self::default)
        }
    }

    fn finish(&self, shell: &mut Shell<'_, Message>) {
        if self.focused && !self.leave {
            shell.capture_event();
        }
    }
}

impl Operation for Fields {
    fn custom(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn std::any::Any) {
        if state.is::<reshiki::accessibility::ButtonFocus>() {
            self.button = true;
        }
    }
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }
    // A single-line field reports itself as a text input just before it
    // reports its focus; multi-line editors report only their focus.
    fn text_input(&mut self, _id: Option<&Id>, _bounds: Rectangle, _state: &mut dyn TextInput) {
        self.single_line = true;
    }
    fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() && !self.button {
            self.focused = true;
            // Add resolves asynchronously; its successful insertion releases focus.
            // Checking a worker path is a validation step. Keep the field
            // ready for corrections, including Select All and Delete.
            if self.leave
                && self.single_line
                && id != Some(&Id::new(super::add_panel::INPUT))
                && id != Some(&Id::new(super::studio3d::WORKER_COMMAND_ID))
            {
                state.unfocus();
            }
        }
        self.single_line = false;
        self.button = false;
    }
}

/// Document tab commands whose desktop keys a browser keeps for its own tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TabKey {
    New,
    Close,
    Next,
    Previous,
}

/// The keys of a `TabKey`: Command+N, Command+W and Control+(Shift+)Tab on the
/// desktop. Browsers never pass Ctrl/⌘+N, W or Tab to the page, so there they
/// are Alt+N, Alt+W and Alt+] / Alt+[, or ⌃N, ⌃W and ⌃] / ⌃[ on a Mac, where
/// Option types characters.
pub(super) fn tab_binding(tab: TabKey) -> (keyboard::Modifiers, &'static str) {
    browser_tab_binding(tab, cfg!(target_arch = "wasm32"), crate::platform::mac())
}

fn browser_tab_binding(
    tab: TabKey,
    browser: bool,
    mac: bool,
) -> (keyboard::Modifiers, &'static str) {
    use keyboard::Modifiers;
    if browser {
        let held = if mac {
            crate::platform::control_modifier()
        } else {
            Modifiers::ALT
        };
        return match tab {
            TabKey::New => (held, "N"),
            TabKey::Close => (held, "W"),
            TabKey::Next => (held, "]"),
            TabKey::Previous => (held, "["),
        };
    }
    match tab {
        TabKey::New => (Modifiers::COMMAND, "N"),
        TabKey::Close => (Modifiers::COMMAND, "W"),
        TabKey::Next => (Modifiers::CTRL, "Tab"),
        TabKey::Previous => (Modifiers::CTRL | Modifiers::SHIFT, "Tab"),
    }
}

pub(super) fn file_message(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<Message> {
    use super::tabs::Action as Tabs;
    // Open Search before a focused editor can consume the command. The modal
    // branch above this router keeps dialogs in charge of their own keys.
    if super::command_palette::is_shortcut(key, modifiers) {
        return Some(Message::Commands(super::command_palette::Action::Open));
    }
    for (tab, message) in [
        (TabKey::New, Message::New),
        (TabKey::Close, Message::Tabs(Tabs::Close(None))),
        (TabKey::Next, Message::Tabs(Tabs::Cycle(true))),
        (TabKey::Previous, Message::Tabs(Tabs::Cycle(false))),
    ] {
        let (held, name) = tab_binding(tab);
        let pressed = match key {
            keyboard::Key::Named(keyboard::key::Named::Tab) => name == "Tab",
            keyboard::Key::Character(c) => c.eq_ignore_ascii_case(name),
            _ => false,
        };
        if pressed && modifiers == held {
            return Some(message);
        }
    }
    if !modifiers.command() || modifiers.alt() {
        return None;
    }
    let keyboard::Key::Character(c) = key else {
        return None;
    };
    if let Some(n) = c.parse::<usize>().ok().filter(|n| (1..=9).contains(n))
        && !modifiers.shift()
    {
        return Some(Message::Tabs(Tabs::Number(n)));
    }
    Some(match c.to_ascii_lowercase().as_str() {
        // The browser has no print dialog to show.
        "p" if !modifiers.shift() && !cfg!(target_arch = "wasm32") => Message::Printing(
            super::printing::Action::Start(reshiki::printing::Scope::Document),
        ),
        "o" if !modifiers.shift() => Message::Open,
        "s" if modifiers.shift() => Message::SaveAs,
        "s" => Message::Save,
        _ => return None,
    })
}

fn activation_event(event: &Event) -> bool {
    // Control is distinct from Command on macOS, but Control+Tab is still a
    // document shortcut. Only unmodified or Shift navigation reaches a modal.
    matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Enter | keyboard::key::Named::Space | keyboard::key::Named::Tab), modifiers, .. }
        | keyboard::Event::KeyReleased { key: keyboard::Key::Named(keyboard::key::Named::Space), modifiers, .. }) if !modifiers.control() && !modifiers.alt() && !modifiers.logo())
}

#[cfg(test)]
mod tests;
