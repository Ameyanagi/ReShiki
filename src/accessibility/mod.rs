//! Semantics and keyboard behavior attached to the controls that are drawn.
//!
//! This layer does not install a native accessibility adapter. Its operations
//! inspect the current Iced widget tree, so an action cannot outlive a removed
//! control or use an earlier enabled state. Platform adapters must additionally
//! validate their window generation before issuing an operation.

mod button;
mod editor;
mod image;
mod inert;
mod operations;
mod scope;
mod select;
mod text_input;
pub mod tree;

pub use button::{Button, button};
pub use editor::editor;
pub use image::{image, static_text, status};
pub use inert::inert;
pub use operations::{Activate, Collect, SetValue, Snapshot};
pub use scope::{FocusControl, focus_scope, focus_scope_with};
pub use select::{Select, select};
pub use text_input::{TextInput, text_input};

use iced::Rectangle;

/// A control's semantic role. Only implemented roles are exposed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Button,
    ToggleButton,
    TextInput,
    TextArea,
    /// A dropdown whose value is its chosen option's name.
    ComboBox,
    /// Read-only text. Status changes are announced politely.
    StaticText,
    Status,
    /// A picture, named for what it shows. It takes no focus or actions.
    Image,
    /// A picture that takes keyboard focus and its own keys, such as a 3D
    /// box turned with the arrow keys. It can be focused, not clicked.
    FocusImage,
}

impl Role {
    /// Assistive technology sets this control's value rather than pressing it.
    pub fn takes_value(self) -> bool {
        matches!(self, Self::TextInput | Self::TextArea | Self::ComboBox)
    }
}

/// A snapshot produced by the actual control during a widget operation.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Stable, explicit identity, independent of label, position and locale.
    pub id: String,
    pub name: String,
    pub role: Role,
    pub enabled: bool,
    pub focused: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub value: Option<String>,
    /// Window-local logical coordinates, with scroll translations applied.
    pub bounds: Rectangle,
    /// Clipped to the window and every containing scroll viewport.
    pub visible_bounds: Option<Rectangle>,
}

/// A live action offered only while its current control is being traversed.
struct LiveAction<Message> {
    id: String,
    message: Option<Message>,
}

#[cfg(test)]
mod tests;

struct ValueQuery {
    id: String,
    value: Option<String>,
}
struct LiveValueAction<Message> {
    id: String,
    message: Option<Message>,
}

/// Marks a foreground popup discovered through the real overlay widget tree.
#[derive(Default)]
pub struct Foreground;

/// Focus is on a button, rather than an editable text surface.
pub struct ButtonFocus;
