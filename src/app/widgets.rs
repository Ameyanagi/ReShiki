//! The panels' shared controls: one segmented choice, the Place and Back
//! commands, a scroll area clear of its scrollbar, a slider with its name and
//! value, the playback transport, and the standard dialog footer and keys.
use super::Message;
use super::animation::{PlaybackMode, PlaybackSpeed};
use super::workspace::{accessible_command, hover_hint, muted_text, segment, segment_track};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{
    Row, Scrollable, Slider, column, container, row, scrollable, slider, text, tooltip,
};
use iced::{Alignment, Element, Length, Padding};
use std::borrow::Cow;
use std::ops::RangeInclusive;
use std::rc::Rc;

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

/// A [`Fit::Dense`] segment's padding left and right: five result tabs
/// fit one row of a 320 pt inspector.
const DENSE_PADDING: f32 = 4.;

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
            Fit::Compact => [4., 10.],
            Fit::Fill => [4., 6.],
            Fit::Dense => [4., DENSE_PADDING],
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

/// A quiet "← {label}" command back to where the panel came from.
pub(in crate::app) fn back_link<'a>(
    id: impl Into<String>,
    label: &str,
) -> reshiki::accessibility::Button<'a, Message> {
    accessible_command(id, label, format!("← {label}")).style(iced::widget::button::text)
}

/// A dialog's footer: `secondary` commands or notes on the left, Cancel and
/// the confirming command on the right.
pub(in crate::app) fn dialog_actions<'a>(
    secondary: impl IntoIterator<Item = Element<'a, Message>>,
    cancel: impl Into<Element<'a, Message>>,
    confirm: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![
        Row::with_children(secondary)
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        cancel.into(),
        confirm.into()
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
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
    id: impl Into<String>,
    name: &'static str,
    value: String,
    slider: impl Fn() -> Slider<'a, f32, Message> + 'a,
) -> Element<'a, Message> {
    let id: String = id.into();
    let track = move || {
        container(slider().width(Length::Fill))
            .id(id.clone())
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

/// A choice's current value and the message that picks another.
pub(in crate::app) type Choice<T> = (T, fn(T) -> Message);

/// One playback transport for every animation: the readout and frame
/// scrubber, then Play, the commands for what plays, Repeat and Speed.
pub(in crate::app) struct Transport<'a> {
    /// The controls' id prefix: `{id}-play`, `{id}-timeline`, `{id}-mode`
    /// and `{id}-speed`.
    pub id: &'static str,
    /// "Play", "Pause", or a first-time label such as "Animate IRC".
    pub label: &'static str,
    /// Play's message; `None` disables it and the scrubber.
    pub toggle: Option<Message>,
    pub playing: bool,
    /// The position, with more said on hover.
    pub readout: String,
    pub detail: Option<String>,
    /// The frame shown of `len`, and how to go to another; one frame has no
    /// scrubber.
    pub frame: usize,
    pub len: usize,
    pub seek: Option<Box<dyn Fn(usize) -> Message + 'a>>,
    /// ← and → step the frames while paused.
    pub step: Option<fn(i32) -> Message>,
    /// A periodic motion has no Repeat.
    pub repeat: Option<Choice<PlaybackMode>>,
    pub speed: Choice<PlaybackSpeed>,
    /// Commands for what plays, such as Place or Export animation…
    pub actions: Vec<Element<'a, Message>>,
}

impl<'a> Transport<'a> {
    pub(in crate::app) fn view(self) -> Element<'a, Message> {
        let id = self.id;
        let enabled = self.toggle.is_some();
        let value = self.detail.as_ref().map_or_else(
            || self.readout.clone(),
            |d| format!("{}. {d}", self.readout),
        );
        let play = accessible_command(format!("{id}-play"), self.label, self.label)
            .value(value)
            .style(crate::appearance::primary)
            .on_press_maybe(self.toggle);
        let readout = text(self.readout).size(12);
        let mut timeline = column![match self.detail {
            Some(detail) => hover_hint(readout, detail, tooltip::Position::Top).into(),
            None => Element::from(readout),
        }]
        .spacing(4);
        if let Some(seek) = self.seek.filter(|_| enabled && self.len > 1) {
            timeline = timeline.push(
                slider(0..=(self.len - 1) as u32, self.frame as u32, move |f| {
                    seek(f as usize)
                })
                .step(1_u32)
                .width(Length::Fill),
            );
        }
        let timeline = match self.step {
            Some(step) => crate::app::xtb::ts::irc::focus::scope(
                format!("{id}-timeline"),
                enabled && !self.playing,
                step,
                timeline,
            ),
            None => timeline.into(),
        };
        let mut controls = row![play].extend(self.actions);
        if let Some((mode, send)) = self.repeat {
            let choices = PlaybackMode::ALL.to_vec();
            controls = controls.push(select(format!("{id}-mode"), "Repeat", choices, mode, send));
        }
        let (speed, send) = self.speed;
        let choices = PlaybackSpeed::ALL.to_vec();
        controls = controls.push(select(format!("{id}-speed"), "Speed", choices, speed, send));
        column![
            timeline,
            controls
                .spacing(6)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(4)
        ]
        .spacing(6)
        .into()
    }
}

/// How a [`SpectrumEditor`] reports an edit.
pub(in crate::app) type OnEdit<'a, T> = Rc<dyn Fn(T) -> Message + 'a>;

/// A typed number of a [`SpectrumEditor`].
pub(in crate::app) struct NumberField<'a> {
    pub name: &'static str,
    pub value: String,
    /// Shown while empty, such as the fitted end of a range.
    pub placeholder: String,
    pub on: OnEdit<'a, String>,
}

/// A [`SpectrumEditor`]'s band width slider.
pub(in crate::app) struct BandWidth {
    pub name: &'static str,
    pub value: f32,
    pub range: RangeInclusive<f32>,
    pub step: f32,
    /// The value as printed beside the slider.
    pub shown: String,
}

/// The band settings every spectrum shares, in a calculation's preview and
/// in a placed figure's Properties alike; each edit applies as it is made.
pub(in crate::app) struct SpectrumEditor<'a> {
    /// The controls' id prefix.
    pub id: &'static str,
    pub lorentzian: bool,
    pub shape: OnEdit<'a, bool>,
    /// From, To and their unit.
    pub range: [NumberField<'a>; 2],
    pub unit: &'static str,
    pub width: BandWidth,
    pub on_width: OnEdit<'a, f32>,
    pub scale: Option<NumberField<'a>>,
    /// Why the typed values are not used.
    pub errors: Vec<String>,
}

impl<'a> SpectrumEditor<'a> {
    pub(in crate::app) fn view(self) -> Element<'a, Message> {
        let id = self.id;
        let shape = self.shape;
        let shapes = segmented(
            [(true, "Lorentzian"), (false, "Gaussian")].map(|(lorentzian, name)| {
                Segment::new(
                    format!("{id}-{}", name.to_lowercase()),
                    name,
                    self.lorentzian == lorentzian,
                    Some(shape(lorentzian)),
                )
                .name(format!("{name} bands"))
            }),
            Fit::Compact,
        );
        let input = |key: &str, field: NumberField<'a>| {
            let on = field.on;
            reshiki::accessibility::text_input(
                format!("{id}-{key}"),
                field.name,
                &field.placeholder,
                &field.value,
            )
            .on_input(move |v| on(v))
            .size(12)
            .padding(3)
            .width(60)
        };
        let [from, to] = self.range;
        let range = row![
            text("From").size(12),
            input("from", from),
            text("To").size(12),
            input("to", to),
            text(self.unit).size(12).style(muted_text),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let BandWidth {
            name,
            value,
            range: bounds,
            step,
            shown,
        } = self.width;
        let on_width = self.on_width;
        let width = labelled_slider(
            format!("{id}-{}-track", name.to_lowercase()),
            name,
            shown,
            move || {
                let on = on_width.clone();
                Slider::new(bounds.clone(), value, move |v| on(v)).step(step)
            },
        );
        let mut editor = column![shapes, range, width].spacing(6);
        if let Some(scale) = self.scale {
            editor = editor.push(
                row![text("Scale").size(12), input("scale", scale)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            );
        }
        editor
            .extend(
                self.errors
                    .into_iter()
                    .map(|error| text(error).size(11).style(text::danger).into()),
            )
            .into()
    }
}

/// A compact pick list with its accessible name.
pub(in crate::app) fn select<'a, T: Clone + PartialEq + ToString + 'static>(
    id: impl Into<String>,
    name: &'static str,
    choices: Vec<T>,
    current: T,
    send: impl Fn(T) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    reshiki::accessibility::select(
        id,
        name,
        choices.clone(),
        current.to_string(),
        send,
        crate::appearance::pick_list(choices, Some(current), send)
            .text_size(12)
            .padding([4, 6]),
    )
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

    /// Summary, Vibrations, Steps, Orbitals and Log in one row of the
    /// 320 pt inspector, whose results leave the tab track 264 px.
    #[test]
    fn five_dense_result_tabs_fit_one_row_of_the_narrowest_inspector() {
        let labels = ["Summary", "Vibrations", "Steps", "Orbitals", "Log"];
        let segments: f32 = labels
            .iter()
            .map(|label| crate::app::workspace::text_width(label, 12.) + 2. * DENSE_PADDING)
            .sum();
        // The track's padding and the gaps between segments.
        let width = segments + 2. * 2. + 2. * (labels.len() - 1) as f32;
        assert!(width <= 264., "{width} px");
    }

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
