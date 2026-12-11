//! Properties and the right-click menu of a placed path animation.
use super::{Action, Edit, ORBITALS};
use crate::app::animation::{PlaybackMode, PlaybackSpeed};
use crate::app::profile_animation::{field, select};
use crate::app::workspace::accessible_command;
use crate::app::xtb::ts::{irc, orbital_diagram::Plot};
use crate::app::{App, Message};
use iced::widget::{checkbox, column, row, rule, slider, text};
use iced::{Element, Length};
use reshiki::graphics::{PathOrbital, StillFrame};
use reshiki::models3d::Style;

/// A choice shown by its label and compared by its value.
#[derive(Clone, Debug)]
pub(super) struct Labeled<T> {
    value: T,
    label: String,
}

impl<T: PartialEq> PartialEq for Labeled<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T> std::fmt::Display for Labeled<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn labeled<T>(value: T, label: impl Into<String>) -> Labeled<T> {
    Labeled {
        value,
        label: label.into(),
    }
}

const STYLES: [Style; 4] = [
    Style::BallStick,
    Style::Stick,
    Style::Wireframe,
    Style::SpaceFilling,
];

impl App {
    /// The orbitals a path animation can show: Off and the frontier tracks
    /// around the HOMO at the saddle, plus the object's own choice.
    pub(super) fn path_animation_orbitals(
        &self,
        id: u64,
    ) -> Option<Vec<Labeled<Option<PathOrbital>>>> {
        let (_, animation) = self.path_animation_of(id).filter(|(_, a)| !a.still_only)?;
        let result = self.path_animation_result(&animation.link)?;
        let path = irc::saved(&result)?;
        let plot = Plot::new(path)?;
        let homo = plot.homo(plot.ts)?;
        let mut tracks: Vec<_> = plot
            .tracks()
            .map(|(id, track)| (plot.level(track, plot.ts), id))
            .filter(|&(level, _)| level + 4 >= homo && level <= homo + 3)
            .collect();
        tracks.sort_unstable();
        let mut choices = vec![labeled(None, "Off")];
        choices.extend(tracks.into_iter().rev().map(|(level, track)| {
            labeled(
                Some(PathOrbital::Canonical(track)),
                format!(
                    "{} · {}",
                    plot.frontier_name(plot.ts, level),
                    plot.track_name(track)
                ),
            )
        }));
        if let Some(own) = animation.orbital
            && !choices.iter().any(|c| c.value == Some(own))
        {
            choices.push(labeled(
                Some(own),
                match own {
                    PathOrbital::Canonical(track) => format!("Track {}", track + 1),
                    PathOrbital::Localized(rank) => format!("Localized {}", rank + 1),
                },
            ));
        }
        Some(choices)
    }

    /// The Properties card of the selected path animation.
    pub(in crate::app) fn path_animation_card(&self) -> Option<Element<'_, Message>> {
        let (g, animation) = self.selected_path_animation()?;
        let id = g.id;
        let result = self.path_animation_result(&animation.link);
        let method = result
            .as_deref()
            .map(|r| super::super::view::method_name(r).to_string());
        let unavailable = self.path_animation_unavailable(animation);
        let current = unavailable.is_none();
        let linked = if animation.still_only {
            super::NOT_LINKED
        } else if result.is_none() {
            "Outdated · its path is not in this file"
        } else if current {
            "Linked to the reaction"
        } else {
            "Outdated · the molecule changed since the calculation"
        };
        let summary = [
            Some("IRC".to_string()),
            method,
            Some(format!("{} frames", animation.frames())),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let (frame, playing) = self.path_animation_frame(id).unwrap_or_default();
        let playable = current;
        let label = if playing { "Pause" } else { "Play" };
        let (readout, detail) = self.path_animation_readout(id);
        let description = detail
            .as_ref()
            .map_or_else(|| readout.clone(), |detail| format!("{readout}. {detail}"));
        let buttons = row![
            accessible_command(
                "path-animation-play",
                format!("{label} the path animation"),
                label
            )
            .value(description)
            .style(crate::appearance::primary)
            .on_press_maybe(playable.then(|| Action::Toggle(id).into())),
            accessible_command(
                "path-animation-export",
                unavailable.map_or_else(
                    || "Export the path animation".to_owned(),
                    |reason| format!("Export the path animation. {reason}")
                ),
                "Export animation…"
            )
            .on_press_maybe(
                (playable && cfg!(not(target_arch = "wasm32"))).then(|| Action::Export(id).into())
            ),
        ]
        .spacing(6)
        .wrap()
        .vertical_spacing(4);
        let mut timeline = column![].spacing(4);
        if playable && animation.frames() > 1 {
            timeline = timeline.push(
                slider(
                    0..=(animation.frames() - 1) as u32,
                    frame as u32,
                    move |f| Action::Seek(id, f as usize).into(),
                )
                .step(1_u32)
                .width(Length::Fill),
            );
        }
        let readout = text(readout).size(11);
        let readout: Element<'_, Message> = match detail {
            Some(detail) => crate::app::workspace::hover_hint(
                readout,
                detail,
                iced::widget::tooltip::Position::Top,
            )
            .into(),
            None => readout.into(),
        };
        timeline = timeline.push(readout);
        // Tab reaches the timeline; ← and → step it while paused.
        let timeline = crate::app::xtb::ts::irc::focus::scope(
            "path-animation-timeline",
            playable && !playing,
            |direction| Action::Step(direction).into(),
            timeline,
        );
        let repeat = select(
            "path-animation-repeat",
            "Repeat",
            PlaybackMode::ALL.to_vec(),
            self.appearance.playback_mode,
            |mode| Action::Repeat(mode).into(),
        );
        let speed = select(
            "path-animation-speed",
            "Speed",
            PlaybackSpeed::ALL.to_vec(),
            self.appearance.playback_speed,
            |speed| Action::Speed(speed).into(),
        );
        let turn = checkbox(animation.turn)
            .label("Turn while playing")
            .text_size(12)
            .on_toggle(move |on| Action::Edit(id, Edit::Turn(on)).into());
        let mut card = column![
            text("Reaction path").size(13),
            text(format!("{summary}\n{linked}")).size(11),
            buttons,
            timeline,
            column![field("Repeat", repeat), field("Speed", speed)].spacing(4),
            turn,
            rule::horizontal(1),
        ]
        .spacing(8);
        // Path orbital meshes are built by the desktop app only.
        let choices = if ORBITALS {
            self.path_animation_orbitals(id)
        } else {
            None
        };
        match choices {
            Some(choices) => {
                let current = choices
                    .iter()
                    .find(|c| c.value == animation.orbital)
                    .cloned()
                    .unwrap_or_else(|| labeled(None, "Off"));
                let orbital = reshiki::accessibility::select(
                    "path-animation-orbital",
                    "Orbital",
                    choices.clone(),
                    current.to_string(),
                    move |choice: Labeled<Option<PathOrbital>>| {
                        Action::Edit(id, Edit::Orbital(choice.value)).into()
                    },
                    crate::appearance::pick_list(choices, Some(current), move |choice| {
                        Action::Edit(id, Edit::Orbital(choice.value)).into()
                    })
                    .text_size(12)
                    .padding([4, 6]),
                );
                card = card.push(field("Orbital", orbital.into())).push(
                    text(
                        self.path_animation_orbital_note(animation)
                            .unwrap_or("Follows the line you click in the orbital diagram."),
                    )
                    .size(11),
                );
            }
            // A still picture has no frames to show an orbital on; its
            // "Not linked" line already says so.
            None if animation.still_only => {}
            None if !ORBITALS => {
                card = card.push(text("Orbitals need the desktop app").size(11));
            }
            None => {
                card = card.push(text("No orbitals were saved with this path.").size(11));
            }
        }
        let still_choices: Vec<_> = animation
            .named_stills()
            .into_iter()
            .map(|still| labeled(still, still.label()))
            .chain([labeled(StillFrame::Frame(frame), "Current frame")])
            .collect();
        let still_current = match animation.still {
            StillFrame::Frame(i) => labeled(StillFrame::Frame(i), format!("Frame {}", i + 1)),
            named => labeled(named, named.label()),
        };
        let still = reshiki::accessibility::select(
            "path-animation-still",
            "Still frame",
            still_choices.clone(),
            still_current.to_string(),
            move |choice: Labeled<StillFrame>| Action::Edit(id, Edit::Still(choice.value)).into(),
            crate::appearance::pick_list(still_choices, Some(still_current), move |choice| {
                Action::Edit(id, Edit::Still(choice.value)).into()
            })
            .text_size(12)
            .padding([4, 6]),
        );
        let styles: Vec<_> = STYLES
            .into_iter()
            .map(|style| labeled(style, crate::app::models3d::name(style)))
            .collect();
        let style_current = labeled(animation.style, crate::app::models3d::name(animation.style));
        let style = reshiki::accessibility::select(
            "path-animation-style",
            "Style",
            styles.clone(),
            style_current.to_string(),
            move |choice: Labeled<Style>| Action::Edit(id, Edit::Style(choice.value)).into(),
            crate::appearance::pick_list(styles, Some(style_current), move |choice| {
                Action::Edit(id, Edit::Style(choice.value)).into()
            })
            .text_size(12)
            .padding([4, 6]),
        );
        let backgrounds = vec![labeled(true, "Soft card"), labeled(false, "Transparent")];
        let background_current = backgrounds
            .iter()
            .find(|b| b.value == animation.card)
            .cloned()
            .unwrap_or_else(|| labeled(true, "Soft card"));
        let background = reshiki::accessibility::select(
            "path-animation-background",
            "Background",
            backgrounds.clone(),
            background_current.to_string(),
            move |choice: Labeled<bool>| Action::Edit(id, Edit::Card(choice.value)).into(),
            crate::appearance::pick_list(backgrounds, Some(background_current), move |choice| {
                Action::Edit(id, Edit::Card(choice.value)).into()
            })
            .text_size(12)
            .padding([4, 6]),
        );
        card = card.push(rule::horizontal(1));
        // A still-only object has no other frame to choose.
        if !animation.still_only {
            card = card
                .push(field("Still frame", still.into()))
                .push(text("Used for print, PDF and copy.").size(11));
        }
        card = card
            .push(field("Style", style.into()))
            .push(field("Background", background.into()))
            .push(
                accessible_command("path-animation-reset", "Reset the 3D view", "Reset view")
                    .on_press(Action::Edit(id, Edit::ResetView).into()),
            );
        Some(card.into())
    }

    /// Play, Export animation… and Reset view for a right-clicked path animation.
    pub(in crate::app) fn path_animation_menu(&self) -> Option<[(&'static str, Message, bool); 3]> {
        let (g, animation) = self.selected_path_animation()?;
        let id = g.id;
        let playing = self
            .path_animation_frame(id)
            .is_some_and(|(_, playing)| playing);
        Some([
            (
                if playing { "Pause" } else { "Play" },
                Action::Toggle(id).into(),
                !animation.still_only,
            ),
            (
                "Export animation…",
                Action::Export(id).into(),
                cfg!(not(target_arch = "wasm32"))
                    && self.path_animation_unavailable(animation).is_none(),
            ),
            ("Reset view", Action::Edit(id, Edit::ResetView).into(), true),
        ])
    }
}
