//! Reusable transport controls for reaction-path animations.
use crate::app::Message;
use crate::app::animation::{PathSample, PlayIn, PlaybackMode, PlaybackSpeed};
use crate::app::workspace::accessible_command;
use crate::appearance::EnergyUnit;
use iced::widget::{column, row, slider, text};
use iced::{Element, Length};

pub(crate) struct Actions {
    pub toggle: Message,
    /// Places the path as its own animation object; `None` hides the button.
    pub place: Option<Message>,
    pub seek: fn(usize) -> Message,
    pub step: fn(i32) -> Message,
    pub mode: fn(PlaybackMode) -> Message,
    pub speed: fn(PlaybackSpeed) -> Message,
}

/// "Play in: Dock · Canvas": where the path or the mode plays, remembered.
pub(crate) fn play_in(current: PlayIn) -> Element<'static, Message> {
    let choice = |choice: PlayIn| -> Element<'static, Message> {
        let on = current == choice;
        let (id, name) = match choice {
            PlayIn::Dock => ("xtb-play-in-dock", "Play in the dock's box"),
            PlayIn::Canvas => ("xtb-play-in-canvas", "Play on the canvas"),
        };
        accessible_command(id, name, choice.to_string())
            .checked(on)
            .style(crate::app::workspace::control(on))
            .on_press(Message::Xtb(crate::app::xtb::Action::Ts(
                crate::app::xtb::ts::Action::PlayIn(choice),
            )))
            .into()
    };
    row![
        text("Play in").size(12),
        row(PlayIn::ALL.map(choice)).spacing(2)
    ]
    .spacing(6)
    .align_y(iced::Alignment::Center)
    .into()
}

pub(crate) struct State {
    pub frame: usize,
    pub len: usize,
    pub playing: bool,
    pub active: bool,
    pub enabled: bool,
    pub initial_label: &'static str,
    pub mode: PlaybackMode,
    pub speed: PlaybackSpeed,
    pub play_in: PlayIn,
}

/// The readout, frame slider and Play row, pinned under the path's plots.
pub(crate) fn view(
    prefix: &'static str,
    state: State,
    sample: PathSample,
    unit: EnergyUnit,
    actions: Actions,
) -> Element<'static, Message> {
    let label = if state.playing {
        "Pause"
    } else if state.active {
        "Play"
    } else {
        state.initial_label
    };
    let frame_label = sample.frame_label(state.frame, state.len);
    let frame_detail = sample.readout(unit, state.frame, state.len);
    let play = accessible_command(prefix, label, label)
        .value(format!("{frame_label}. {frame_detail}"))
        .on_press_maybe(state.enabled.then_some(actions.toggle));
    let mode = reshiki::accessibility::select(
        format!("{prefix}-mode"),
        "Playback mode",
        PlaybackMode::ALL.to_vec(),
        state.mode.to_string(),
        actions.mode,
        crate::appearance::pick_list(PlaybackMode::ALL, Some(state.mode), actions.mode)
            .text_size(12)
            .padding(6),
    );
    let speed = reshiki::accessibility::select(
        format!("{prefix}-speed"),
        "Playback speed",
        PlaybackSpeed::ALL.to_vec(),
        state.speed.to_string(),
        actions.speed,
        crate::appearance::pick_list(PlaybackSpeed::ALL, Some(state.speed), actions.speed)
            .text_size(12)
            .padding(6),
    );
    let place = actions.place.map(|message| {
        accessible_command(
            format!("{prefix}-place"),
            "Place the path animation on the drawing",
            "Place path animation",
        )
        .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
        .style(crate::appearance::outline)
        .on_press_maybe(state.enabled.then_some(message))
    });
    let mut transport = row![play];
    if let Some(place) = place {
        transport = transport.push(place);
    }
    let transport = transport
        .push(mode)
        .push(speed)
        .push(play_in(state.play_in))
        .spacing(6)
        .align_y(iced::Alignment::Center)
        .wrap();
    let readout = crate::app::workspace::hover_hint(
        text(frame_label).size(12),
        frame_detail,
        iced::widget::tooltip::Position::Top,
    );
    let mut timeline = column![readout].spacing(6);
    if state.enabled && state.len > 1 {
        let seek = actions.seek;
        timeline = timeline.push(
            slider(
                0..=(state.len - 1) as u32,
                state.frame as u32,
                move |frame| seek(frame as usize),
            )
            .step(1_u32)
            .width(Length::Fill),
        );
    }
    column![
        super::focus::scope(
            format!("{prefix}-path"),
            !state.playing && state.enabled,
            actions.step,
            timeline
        ),
        transport
    ]
    .spacing(6)
    .into()
}
