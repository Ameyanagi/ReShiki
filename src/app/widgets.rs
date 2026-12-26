//! The panels' shared controls: one segmented choice, the Place and Back
//! commands, a scroll area clear of its scrollbar, a slider with its name and
//! value, the playback transport, and the standard dialog footer and keys.
use super::Message;
use super::animation::{PlaybackMode, PlaybackSpeed};
use super::icons::{Glyph, Icon};
use super::workspace::{accessible_command, hover_hint, muted_text, segment, segment_track};
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::{
    Row, Scrollable, Slider, canvas, column, container, row, scrollable, slider, text, tooltip,
};
use iced::{Alignment, Element, Length, Padding, Renderer, Size, Theme};
use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;

/// Keep the last plot in its widget. Iced tracks canvas size, while the
/// caller identifies the plotted data and any marks drawn into that layer.
pub(in crate::app) struct PlotCache<K> {
    key: RefCell<Option<PlotKey<K>>>,
    geometry: canvas::Cache,
}

#[derive(PartialEq)]
struct PlotKey<K> {
    data: K,
    palette: iced::theme::Palette,
    dark: bool,
    font: &'static str,
    font_generation: usize,
}

impl<K> Default for PlotCache<K> {
    fn default() -> Self {
        Self {
            key: RefCell::new(None),
            geometry: canvas::Cache::new(),
        }
    }
}

impl<K: PartialEq> PlotCache<K> {
    pub(in crate::app) fn draw(
        &self,
        renderer: &Renderer,
        theme: &Theme,
        size: Size,
        data: K,
        paint: impl FnOnce(&mut canvas::Frame),
    ) -> canvas::Geometry {
        let key = PlotKey {
            data,
            palette: theme.palette(),
            dark: crate::appearance::is_dark(theme),
            font: reshiki::style::ui_font_family(),
            font_generation: reshiki::style::font_generation(),
        };
        if self.key.borrow().as_ref() != Some(&key) {
            self.key.replace(Some(key));
            self.geometry.clear();
        }
        self.geometry.draw(renderer, size, paint)
    }
}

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
const DENSE_PADDING: f32 = 3.;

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

/// [`Fit::Dense`] options in one row. When they overflow the width, it shows
/// the whole options on one page between ‹ and › under `id` that `page` to
/// the previous or next options, so no option peeks out clipped. `first` is
/// `None` to keep the selected option visible automatically.
pub(in crate::app) fn dense_segmented<'a>(
    id: &'static str,
    segments: Vec<Segment<'a>>,
    first: Option<usize>,
    page: fn(usize) -> Message,
) -> Element<'a, Message> {
    let widths: Vec<f32> = segments
        .iter()
        .map(|segment| super::workspace::text_width(&segment.label, 12.) + 2. * DENSE_PADDING)
        .collect();
    // The track's padding and the gaps between segments, as laid out.
    let natural = widths.iter().map(|width| width + 2.).sum::<f32>() + 2.;
    iced::widget::responsive(move |size| {
        let row = |skip, take| {
            let shown = segments.iter().skip(skip).take(take).cloned();
            Row::with_children(shown.map(|s| s.view(Fit::Dense))).spacing(2)
        };
        if size.width >= natural || segments.is_empty() {
            return track(row(0, segments.len()), Fit::Dense);
        }
        let chevron = super::workspace::text_width("›", 13.) + 2. * DENSE_PADDING;
        let room = size.width - 4. - 2. * (chevron + 2.);
        // How many whole options from `start` fit; always at least one.
        let fit = |start: usize| {
            let mut used = -2.;
            (widths.iter().skip(start))
                .take_while(|&width| {
                    used += width + 2.;
                    used <= room
                })
                .count()
                .max(1)
        };
        let first = match first {
            Some(first) => first.min(segments.len() - 1),
            None => {
                let selected = segments.iter().position(|s| s.selected).unwrap_or(0);
                let mut start = 0;
                while start + fit(start) <= selected {
                    start += fit(start);
                }
                start
            }
        };
        let next = first + fit(first);
        // The page before ends at the option before `first`.
        let previous = (0..first).find(|&start| start + fit(start) >= first);
        let chevron = |key: &str, glyph, name: &str, to: Option<usize>| {
            reshiki::accessibility::button(format!("{id}-{key}"), name, text(glyph).size(13))
                .padding([3., DENSE_PADDING])
                .style(|theme, status| {
                    let mut style = segment(false)(theme, status);
                    if status != iced::widget::button::Status::Disabled {
                        style.text_color = theme.palette().text;
                    }
                    style
                })
                .on_press_maybe(to.map(page))
        };
        track(
            row![
                chevron("previous", "‹", "Show the previous tabs", previous),
                container(row(first, next - first)).width(Length::Fill),
                chevron(
                    "next",
                    "›",
                    "Show more tabs",
                    (next < segments.len()).then_some(next)
                ),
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
        // Reserve room for both pick lists at the narrow inspector width.
        let playback = iced::widget::responsive(move |size| {
            let play_id = format!("{id}-play");
            let play: Element<'_, Message> = if self.repeat.is_some() && size.width < 288. {
                let icon = if self.playing {
                    Icon::Pause
                } else {
                    Icon::Play
                };
                let glyph = iced::widget::canvas(Glyph(icon, enabled))
                    .width(24)
                    .height(24);
                let button = reshiki::accessibility::button(play_id, self.label, glyph)
                    .padding([3, 4])
                    .style(crate::appearance::secondary)
                    .value(value.clone())
                    .on_press_maybe(self.toggle.clone());
                hover_hint(button, self.label, tooltip::Position::Top).into()
            } else {
                accessible_command(play_id, self.label, self.label)
                    .value(value.clone())
                    .on_press_maybe(self.toggle.clone())
                    .into()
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
            row![play]
                .push(repeat)
                .push(speed)
                .spacing(4)
                .align_y(Alignment::Center)
                .into()
        })
        .height(Length::Shrink);
        let commands = [self.place, self.export, self.more]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let commands = (!commands.is_empty()).then(|| {
            Row::with_children(commands)
                .spacing(4)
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

    #[tokio::test]
    async fn plot_cache_repaints_on_data_marker_theme_size_and_font_changes() {
        let renderer = renderer().await;
        let cache = PlotCache::default();
        let light = Theme::Light;
        let tinted = Theme::custom(
            "Tint",
            iced::theme::Palette {
                primary: iced::Color::from_rgb8(0, 120, 120),
                ..light.palette()
            },
        );
        let mut paints = 0;
        let mut show = |source, marker, theme: &Theme, width| {
            cache.draw(
                &renderer,
                theme,
                Size::new(width, 106.),
                (source, marker),
                |_| paints += 1,
            );
            paints
        };
        assert_eq!(show(1, 0, &light, 260.), 1);
        for _ in 0..24 {
            assert_eq!(show(1, 0, &light, 260.), 1);
        }
        assert_eq!(show(1, 1, &light, 260.), 2);
        assert_eq!(show(2, 1, &light, 260.), 3);
        assert_eq!(show(2, 1, &tinted, 260.), 4);
        assert_eq!(show(2, 1, &tinted, 320.), 5);
        assert_eq!(show(2, 1, &tinted, 320.), 5);
        // Simulate a fallback font arriving without modifying the process-wide
        // font registry used by other canvas tests.
        cache.key.borrow_mut().as_mut().unwrap().font_generation = usize::MAX;
        assert_eq!(show(2, 1, &tinted, 320.), 6);
        assert_eq!(show(2, 1, &tinted, 320.), 6);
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

    fn result_tabs<'a>(selected: &'static str, first: Option<usize>) -> Element<'a, Message> {
        dense_segmented(
            "tabs",
            RESULT_TABS
                .map(|label| Segment::new(label.to_lowercase(), label, label == selected, None))
                .into(),
            first,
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

    /// Dense tabs keep one row at every width: whole at 320 pt with no
    /// chevrons, and at the 260 pt resize floor paged between ‹ and ›, each
    /// page whole tabs only, so none peeks out clipped. A new track starts at
    /// its first page: ‹ disabled, › enabled.
    #[tokio::test]
    async fn dense_tabs_keep_one_row_and_page_whole_tabs_in_a_260_pt_inspector() {
        let mut renderer = renderer().await;
        let mut page = |width, selected, first| {
            let nodes = controls(&mut renderer, result_tabs(selected, first), width);
            let find = |id: &str| nodes.iter().find(|n| n.id == id).cloned();
            let tabs: Vec<_> = RESULT_TABS
                .iter()
                .filter_map(|label| find(&label.to_lowercase()))
                .collect();
            for tab in &tabs {
                let visible = tab.visible_bounds.expect("a shown tab is visible");
                assert!(visible.width + 0.5 >= tab.bounds.width, "{width}: {tab:?}");
                assert_eq!(tab.bounds.y, tabs[0].bounds.y, "{width}: one row");
            }
            let chevrons: Vec<_> = ["tabs-previous", "tabs-next"]
                .into_iter()
                .filter_map(find)
                .collect();
            (tabs, chevrons)
        };
        let (tabs, chevrons) = page(TABS_320, "Summary", None);
        assert_eq!(tabs.len(), RESULT_TABS.len());
        assert!(chevrons.is_empty(), "{chevrons:?}");

        let (front, chevrons) = page(TABS_260, "Summary", None);
        assert!(front.len() < RESULT_TABS.len() && front[0].id == "summary");
        let [previous, next] = [&chevrons[0], &chevrons[1]];
        assert!(!previous.enabled && next.enabled);
        let last = front.last().unwrap().bounds;
        assert!(previous.bounds.x + previous.bounds.width <= front[0].bounds.x);
        assert!(last.x + last.width <= next.bounds.x);
        assert!(next.bounds.x + next.bounds.width <= TABS_260 + 0.5);
        assert_eq!((previous.bounds.y, next.bounds.y), (last.y, last.y));
        let (rest, chevrons) = page(TABS_260, "Summary", Some(front.len()));
        assert_eq!(front.len() + rest.len(), RESULT_TABS.len());
        assert!(chevrons[0].enabled && !chevrons[1].enabled);
        // Selecting a later tab (e.g. Back to results -> Orbitals) automatically opens its page.
        let (auto_rest, chevrons) = page(TABS_260, "Orbitals", None);
        assert!(auto_rest.iter().any(|tab| tab.id == "orbitals"));
        assert!(chevrons[0].enabled && !chevrons[1].enabled);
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
            playing: label == "Pause",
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
                let label = transport.label;
                let nodes = controls(&mut renderer, transport.view(), width);
                assert!(nodes.iter().any(|n| n.id == "t-play" && n.name == label));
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
                    speed.width >= text_width("0.25×", 12.) + 12. && speed.x + speed.width <= width,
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
}
