//! The panels' shared controls: one segmented choice, the Place command, a
//! scroll area clear of its scrollbar, a slider with its name and value, and
//! the standard dialog keys.
use super::Message;
use super::workspace::{hover_hint, muted_text, segment, segment_track};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{Row, Scrollable, Slider, column, container, row, scrollable, text, tooltip};
use iced::{Alignment, Element, Length, Padding};
use std::borrow::Cow;

/// Room on the right of scrolled content, so the scrollbar covers nothing.
pub(in crate::app) const SCROLLBAR_GUTTER: f32 = 12.;
/// A [`labelled_slider`]'s name and value columns, and its shortest usable
/// track.
const SLIDER_NAME_WIDTH: f32 = 76.;
const SLIDER_VALUE_WIDTH: f32 = 52.;
const SLIDER_MIN_TRACK: f32 = 120.;
/// The narrowest width that keeps a [`labelled_slider`] on one line.
pub(in crate::app) const SLIDER_ROW_MIN_WIDTH: f32 =
    SLIDER_NAME_WIDTH + SLIDER_VALUE_WIDTH + 12. + SLIDER_MIN_TRACK;

/// How a [`segmented`] control uses its width.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Fit {
    /// Each segment as wide as its label.
    Compact,
    /// [`Fit::Compact`] with tighter padding, for many options in a narrow
    /// panel.
    Dense,
    /// The track fills the width and its segments share it equally.
    Fill,
}

/// One option of a [`segmented`] control.
pub(in crate::app) struct Segment<'a> {
    id: String,
    label: Cow<'a, str>,
    name: Option<String>,
    selected: bool,
    message: Option<Message>,
    hint: Option<Cow<'a, str>>,
}

impl<'a> Segment<'a> {
    /// A segment named by its label; no `message` leaves it disabled.
    pub(in crate::app) fn new(
        id: impl Into<String>,
        label: impl Into<Cow<'a, str>>,
        selected: bool,
        message: Option<Message>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: None,
            selected,
            message,
            hint: None,
        }
    }

    /// An accessible name that says more than the label.
    pub(in crate::app) fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// A hover hint, such as why the segment is disabled.
    pub(in crate::app) fn hint(mut self, hint: impl Into<Cow<'a, str>>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// The segment's button alone, for a [`track`] laid out by its caller.
    pub(in crate::app) fn view(self, fit: Fit) -> Element<'a, Message> {
        let fill = fit == Fit::Fill;
        let label = text(self.label.clone()).size(12);
        let name = self.name.unwrap_or_else(|| self.label.into_owned());
        let button = reshiki::accessibility::button(
            self.id,
            name,
            if fill {
                label.width(Length::Fill).center()
            } else {
                label
            },
        )
        .checked(self.selected)
        .padding(match fit {
            Fit::Compact => [4, 10],
            Fit::Fill | Fit::Dense => [4, 6],
        })
        .width(if fill { Length::Fill } else { Length::Shrink })
        .style(segment(self.selected))
        .on_press_maybe(self.message);
        match self.hint {
            Some(hint) => hover_hint(button, hint, tooltip::Position::Top).into(),
            None => button.into(),
        }
    }
}

/// Options in a recessed track; the chosen one has its own raised surface.
pub(in crate::app) fn segmented<'a>(
    segments: impl IntoIterator<Item = Segment<'a>>,
    fit: Fit,
) -> Element<'a, Message> {
    track(
        Row::with_children(segments.into_iter().map(|segment| segment.view(fit))).spacing(2),
        fit,
    )
}

/// The recessed track behind segments, for options with their own content
/// or layout.
pub(in crate::app) fn track<'a>(
    options: impl Into<Element<'a, Message>>,
    fit: Fit,
) -> Element<'a, Message> {
    container(options)
        .padding(2)
        .width(if fit == Fit::Fill {
            Length::Fill
        } else {
            Length::Shrink
        })
        .style(segment_track)
        .into()
}

/// A command that adds something to the drawing, outlined so it stands out
/// from the panel's other commands.
pub(in crate::app) fn place_button<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    label: impl text::IntoFragment<'a>,
) -> reshiki::accessibility::Button<'a, Message> {
    reshiki::accessibility::button(id, name, text(label).size(12))
        .padding([4, 8])
        .style(crate::appearance::outline)
}

/// A vertical scroll area whose content keeps clear of the scrollbar.
pub(in crate::app) fn padded_scrollable<'a>(
    content: impl Into<Element<'a, Message>>,
) -> Scrollable<'a, Message> {
    scrollable(container(content).padding(Padding::ZERO.right(SCROLLBAR_GUTTER)))
}

/// A slider with its name and value beside it, or above it when that would
/// leave the track shorter than [`SLIDER_MIN_TRACK`]: a narrow panel keeps a
/// usable track. The track's container is `id`.
pub(in crate::app) fn labelled_slider<'a>(
    id: &'static str,
    name: &'static str,
    value: String,
    slider: impl Fn() -> Slider<'a, f32, Message> + 'a,
) -> Element<'a, Message> {
    let track = move || {
        container(slider().width(Length::Fill))
            .id(id)
            .width(Length::Fill)
    };
    iced::widget::responsive(move |size| {
        let name = text(name).size(12);
        let value = text(value.clone()).size(12).style(muted_text);
        if size.width >= SLIDER_ROW_MIN_WIDTH {
            row![
                name.width(SLIDER_NAME_WIDTH),
                track(),
                value.width(SLIDER_VALUE_WIDTH)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        } else {
            column![row![name.width(Length::Fill), value].spacing(6), track()]
                .spacing(2)
                .into()
        }
    })
    .height(Length::Shrink)
    .into()
}

/// A dialog's keys before its fields: Esc alone dismisses it, and ⌘Return
/// (Ctrl+Return on Windows and Linux) confirms it when it has a confirmation.
pub(in crate::app) fn standard_modal_key(
    key: &Key,
    modifiers: Modifiers,
    on_escape: Message,
    on_cmd_enter: Option<Message>,
) -> Option<Message> {
    match key {
        Key::Named(Named::Escape) if modifiers.is_empty() => Some(on_escape),
        Key::Named(Named::Enter) if modifiers.command() => on_cmd_enter,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_modal_keys_dismiss_and_confirm() {
        let key = |named| Key::Named(named);
        let keys = |named, modifiers| {
            standard_modal_key(
                &key(named),
                modifiers,
                Message::Escape,
                Some(Message::ToggleHelp),
            )
        };
        assert!(matches!(
            keys(Named::Escape, Modifiers::empty()),
            Some(Message::Escape)
        ));
        assert!(keys(Named::Escape, Modifiers::SHIFT).is_none());
        assert!(matches!(
            keys(Named::Enter, Modifiers::COMMAND),
            Some(Message::ToggleHelp)
        ));
        assert!(keys(Named::Enter, Modifiers::empty()).is_none());
        assert!(
            standard_modal_key(
                &key(Named::Enter),
                Modifiers::COMMAND,
                Message::Escape,
                None
            )
            .is_none()
        );
    }
}
