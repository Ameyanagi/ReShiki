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
/// A [`Fit::Dense`] track's scrollbar, under its segments only while they
/// overflow it.
const DENSE_SCROLLBAR: f32 = 2.;
/// How far one [`dense_segmented`] chevron scrolls its options.
pub(in crate::app) const DENSE_STEP: f32 = 96.;

/// How a [`segmented`] control uses its width.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Fit {
    /// Each segment as wide as its label.
    Compact,
    /// [`Fit::Compact`] with tighter padding, for many options in a narrow
    /// panel: always one row, scrolled sideways when the panel is narrower.
    Dense,
    /// The track fills the width and its segments share it equally.
    Fill,
}

/// One option of a [`segmented`] control.
#[derive(Clone)]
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
/// [`Fit::Dense`] options go through [`dense_segmented`].
pub(in crate::app) fn segmented<'a>(
    segments: impl IntoIterator<Item = Segment<'a>>,
    fit: Fit,
) -> Element<'a, Message> {
    track(
        Row::with_children(segments.into_iter().map(|segment| segment.view(fit))).spacing(2),
        fit,
    )
}

/// [`Fit::Dense`] options in one row scrolled sideways under `id`. When they
/// overflow the width, ‹ and › on either side step them by
/// [`DENSE_STEP`]: `scroll` makes that message from the signed step.
pub(in crate::app) fn dense_segmented<'a>(
    id: &'static str,
    segments: Vec<Segment<'a>>,
    scroll: fn(f32) -> Message,
) -> Element<'a, Message> {
    // The track's padding and the gaps between segments, as laid out.
    let natural = segments
        .iter()
        .map(|segment| super::workspace::text_width(&segment.label, 12.) + 2. * DENSE_PADDING)
        .sum::<f32>()
        + 2. * segments.len().saturating_sub(1) as f32
        + 4.;
    iced::widget::responsive(move |size| {
        let options = scrollable(
            Row::with_children(segments.iter().cloned().map(|s| s.view(Fit::Dense))).spacing(2),
        )
        .id(id)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new()
                .width(DENSE_SCROLLBAR)
                .scroller_width(DENSE_SCROLLBAR)
                .spacing(DENSE_SCROLLBAR),
        ));
        if size.width >= natural {
            return track(options, Fit::Dense);
        }
        let chevron = |key: &str, glyph, name: &str, step| {
            reshiki::accessibility::button(format!("{id}-{key}"), name, text(glyph).size(12))
                .padding([4., DENSE_PADDING])
                .style(segment(false))
                .on_press(scroll(step))
        };
        track(
            row![
                chevron("previous", "‹", "Scroll the tabs back", -DENSE_STEP),
                options.width(Length::Fill),
                chevron("next", "›", "Scroll to more tabs", DENSE_STEP),
            ]
            .spacing(2),
            Fit::Fill,
        )
    })
    .height(Length::Shrink)
    .into()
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

/// `label` for display, with its scientific tokens glued so a line never
/// breaks inside them: hyphens become non-breaking ("GFN2‑xTB"), word joiners
/// hold `/` and `–` to their neighbours ("kcal/mol", "C1–C2"), and σ or π keeps
/// its bond label on the same line. Copied and spoken text stays plain.
pub(in crate::app) fn no_break(label: &str) -> String {
    let mut out = String::with_capacity(label.len() + 8);
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '-' => out.push('\u{2011}'),
            '/' | '–' => out.extend(['\u{2060}', c, '\u{2060}']),
            'σ' | 'π' if chars.next_if_eq(&' ').is_some() => out.extend([c, '\u{a0}']),
            _ => out.push(c),
        }
    }
    out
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
/// scrubber; Play, Repeat and Speed on one row; then Place and Export.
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
    /// Adds what plays to the drawing, such as "Place path animation".
    pub place: Option<Element<'a, Message>>,
    /// "Export animation…", or the file a build without video export writes.
    pub export: Option<Element<'a, Message>>,
    /// One more setting for what plays, after Export, such as the energy
    /// profile's Motion.
    pub more: Option<Element<'a, Message>>,
}

impl<'a> Transport<'a> {
    pub(in crate::app) fn view(self) -> Element<'a, Message> {
        let id = self.id;
        let enabled = self.toggle.is_some();
        let value = self.detail.as_ref().map_or_else(
            || self.readout.clone(),
            |d| format!("{}. {d}", self.readout),
        );
        // Secondary, so the panel's Run stays the one primary command.
        let play = accessible_command(format!("{id}-play"), self.label, self.label)
            .value(value)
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
            Some(step) => super::animation::focus::scope(
                format!("{id}-timeline"),
                enabled && !self.playing,
                step,
                timeline,
            ),
            None => timeline.into(),
        };
        let repeat = self.repeat.map(|(mode, send)| {
            select(
                format!("{id}-mode"),
                "Repeat",
                PlaybackMode::ALL.to_vec(),
                mode,
                send,
            )
        });
        let (speed, send) = self.speed;
        let speed = select(
            format!("{id}-speed"),
            "Speed",
            PlaybackSpeed::ALL.to_vec(),
            speed,
            send,
        );
        let playback = row![play]
            .push(repeat)
            .push(speed)
            .spacing(6)
            .align_y(Alignment::Center);
        let commands = [self.place, self.export, self.more]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let commands = (!commands.is_empty()).then(|| {
            Row::with_children(commands)
                .spacing(6)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(4)
        });
        column![timeline, playback].push(commands).spacing(6).into()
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

    use crate::app::workspace::{accessible_command, text_width};
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced::{Rectangle, Size};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::{Collect, Node};

    const RESULT_TABS: [&str; 5] = ["Summary", "Vibrations", "Steps", "Orbitals", "Log"];
    /// The result tab track's width in a 320 pt and a 260 pt inspector.
    const TABS_320: f32 = 264.;
    const TABS_260: f32 = 204.;
    /// The inspector content column in a 320 pt and a 260 pt inspector.
    const CONTENT_320: f32 = 288.;
    const CONTENT_260: f32 = 228.;

    async fn renderer() -> iced::Renderer {
        <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            Some("tiny-skia"),
        )
        .await
        .unwrap()
    }

    /// `view`'s accessible controls laid out `width` wide.
    fn controls(
        renderer: &mut iced::Renderer,
        view: Element<'_, Message>,
        width: f32,
    ) -> Vec<Node> {
        let size = Size::new(width, 400.);
        let mut ui = UserInterface::build(view, size, Cache::new(), renderer);
        let mut collect = Collect::new(Rectangle::with_size(size));
        ui.operate(renderer, &mut operation::black_box(&mut collect));
        collect.snapshot().nodes.clone()
    }

    fn bounds(nodes: &[Node], id: &str) -> Rectangle {
        nodes.iter().find(|n| n.id == id).expect(id).bounds
    }

    fn result_tabs<'a>() -> Element<'a, Message> {
        dense_segmented(
            "tabs",
            RESULT_TABS
                .map(|label| Segment::new(label.to_lowercase(), label, label == "Summary", None))
                .into(),
            |_| Message::Escape,
        )
    }

    /// Summary, Vibrations, Steps, Orbitals and Log in one row of the
    /// 320 pt inspector, whose results leave the tab track 264 px.
    #[test]
    fn five_dense_result_tabs_fit_one_row_of_a_320_pt_inspector() {
        let segments: f32 = RESULT_TABS
            .iter()
            .map(|label| text_width(label, 12.) + 2. * DENSE_PADDING)
            .sum();
        // The track's padding and the gaps between segments.
        let width = segments + 2. * 2. + 2. * (RESULT_TABS.len() - 1) as f32;
        assert!(width <= TABS_320, "{width} px");
    }

    /// Dense tabs keep one row at every width: whole at 320 pt, and at the
    /// 260 pt resize floor scrolled sideways between ‹ and › that reach the
    /// clipped tabs, rather than wrapped.
    #[tokio::test]
    async fn dense_tabs_keep_one_row_and_scroll_in_a_260_pt_inspector() {
        let mut renderer = renderer().await;
        for (width, overflows) in [(TABS_320, false), (TABS_260, true)] {
            let nodes = controls(&mut renderer, result_tabs(), width);
            let tabs = RESULT_TABS.map(|label| bounds(&nodes, &label.to_lowercase()));
            assert!(
                tabs.iter().all(|tab| tab.y == tabs[0].y),
                "{width}: {tabs:?}"
            );
            assert!(tabs.windows(2).all(|pair| pair[1].x > pair[0].x));
            let log = nodes.iter().find(|n| n.id == "log").unwrap();
            let clipped = log
                .visible_bounds
                .is_none_or(|v| v.width + 0.5 < log.bounds.width);
            assert_eq!(clipped, overflows, "{width}: {log:?}");
            let chevrons: Vec<_> = ["tabs-previous", "tabs-next"]
                .iter()
                .filter_map(|id| nodes.iter().find(|n| n.id == *id))
                .collect();
            if overflows {
                assert_eq!(chevrons.len(), 2, "{width}");
                let [previous, next] = [chevrons[0], chevrons[1]];
                assert!(previous.enabled && next.enabled);
                assert!(previous.bounds.x + previous.bounds.width <= tabs[0].x);
                assert!(next.bounds.x + next.bounds.width <= width + 0.5);
                assert!(next.visible_bounds.is_some(), "{next:?}");
                assert_eq!((previous.bounds.y, next.bounds.y), (tabs[0].y, tabs[0].y));
            } else {
                assert!(chevrons.is_empty(), "{width}: {chevrons:?}");
            }
        }
    }

    /// Each panel's transport at its widest: the first-time IRC label, the
    /// longest Repeat, and every command each one carries.
    fn transports<'a>() -> [(&'static str, Transport<'a>); 4] {
        let command = |id: &str, label: &'static str| -> Option<Element<'a, Message>> {
            Some(
                accessible_command(id, label, label)
                    .on_press(Message::Escape)
                    .into(),
            )
        };
        let place = |label: &'static str| -> Option<Element<'a, Message>> {
            Some(place_button("t-place", label, label).into())
        };
        let transport = |label, repeat: bool, place, export, more| Transport {
            id: "t",
            label,
            toggle: Some(Message::Escape),
            playing: false,
            readout: "Frame 12 of 40".into(),
            detail: None,
            frame: 12,
            len: 40,
            seek: Some(Box::new(|_| Message::Escape)),
            step: None,
            repeat: repeat.then_some((PlaybackMode::BackAndForth, |_| Message::Escape)),
            speed: (PlaybackSpeed::OneAndHalf, |_| Message::Escape),
            place,
            export,
            more,
        };
        let export = || command("t-export", "Export animation…");
        let motion = Some(select(
            "t-more",
            "Motion",
            vec![
                crate::app::profile_animation::Motion::Steps,
                crate::app::profile_animation::Motion::Smooth,
            ],
            crate::app::profile_animation::Motion::Smooth,
            |_| Message::Escape,
        ));
        [
            (
                "vibrations",
                transport("Pause", false, place("Place arrows view"), export(), None),
            ),
            (
                "irc",
                transport(
                    "Animate IRC",
                    true,
                    place("Place path animation"),
                    export(),
                    None,
                ),
            ),
            (
                "placed path",
                transport("Pause", true, None, export(), None),
            ),
            ("profile", transport("Pause", true, None, export(), motion)),
        ]
    }

    /// Play, Repeat and Speed share the first row and the commands the
    /// second: no transport takes a third row in a 320 pt inspector, and
    /// playback stays whole at the 260 pt floor.
    #[tokio::test]
    async fn every_transport_keeps_playback_on_one_row_and_commands_on_the_next() {
        let mut renderer = renderer().await;
        for width in [CONTENT_320, CONTENT_260] {
            for (name, transport) in transports() {
                let commands = ["t-place", "t-export", "t-more"]
                    .into_iter()
                    .filter(|id| match *id {
                        "t-place" => transport.place.is_some(),
                        "t-export" => transport.export.is_some(),
                        _ => transport.more.is_some(),
                    })
                    .collect::<Vec<_>>();
                let nodes = controls(&mut renderer, transport.view(), width);
                let play = bounds(&nodes, "t-play");
                let speed = bounds(&nodes, "t-speed");
                let row = play.center_y();
                assert_eq!(
                    speed.center_y(),
                    row,
                    "{name} at {width}: Speed left Play's row"
                );
                if let Some(mode) = nodes.iter().find(|n| n.id == "t-mode") {
                    assert_eq!(mode.bounds.center_y(), row, "{name} at {width}: {mode:?}");
                }
                assert!(
                    speed.x + speed.width <= width,
                    "{name} at {width}: {speed:?}"
                );
                let rows = commands
                    .iter()
                    .map(|id| bounds(&nodes, id))
                    .inspect(|command| assert!(command.y > play.y + play.height))
                    .map(|command| command.center_y())
                    .fold(Vec::<f32>::new(), |mut rows, y| {
                        if !rows.contains(&y) {
                            rows.push(y);
                        }
                        rows
                    });
                if width == CONTENT_320 {
                    assert_eq!(rows.len(), 1, "{name} at {width}: {nodes:?}");
                }
            }
        }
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

    #[test]
    fn no_break_glues_methods_units_and_bond_labels() {
        assert_eq!(no_break("GFN2-xTB"), "GFN2\u{2011}xTB");
        assert_eq!(no_break("1.5 kcal/mol"), "1.5 kcal\u{2060}/\u{2060}mol");
        assert_eq!(no_break("σ C1–C2"), "σ\u{a0}C1\u{2060}–\u{2060}C2");
        assert_eq!(no_break("π* · −3.2 eV"), "π* · −3.2 eV");
    }
}
