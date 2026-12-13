//! Properties and the right-click menu of a placed path animation.
use super::{Action, Edit, ORBITALS, ViewMode};
use crate::app::profile_animation::field;
use crate::app::widgets::{Fit, Segment, segmented, select};
use crate::app::workspace::{accessible_command, muted_text};
use crate::app::xtb::ts::{irc, orbital_diagram::Plot};
use crate::app::{App, Message};
use iced::Element;
use iced::widget::{checkbox, column, rule, text};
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
                self.path_animation_orbital_label(animation, own),
            ));
        }
        Some(choices)
    }

    /// Frontier canonical tracks plus any localized orbitals (and already-added
    /// panels) for the Multi MO checklist in Properties.
    fn path_animation_panel_options(&self, id: u64) -> Option<Vec<(PathOrbital, String)>> {
        let (_, animation) = self.path_animation_of(id).filter(|(_, a)| !a.still_only)?;
        let result = self.path_animation_result(&animation.link)?;
        let path = irc::saved(&result)?;
        let plot = Plot::new(path)?;
        let homo = plot.homo(plot.ts);
        let mut canonical: Vec<_> = plot
            .tracks()
            .map(|(track_id, track)| (plot.level(track, plot.ts), track_id))
            .filter(|&(level, track_id)| {
                let in_frontier = homo.is_none_or(|h| level + 3 >= h && level <= h + 3);
                in_frontier
                    || animation
                        .panels
                        .iter()
                        .any(|p| p.orbital == PathOrbital::Canonical(track_id))
            })
            .collect();
        canonical.sort_unstable();
        let mut options: Vec<(PathOrbital, String)> = canonical
            .into_iter()
            .rev()
            .map(|(level, track_id)| {
                let orbital = PathOrbital::Canonical(track_id);
                let label = format!(
                    "{} · {}",
                    plot.spin_label(plot.frontier_name(plot.ts, level)),
                    plot.track_name(track_id)
                );
                (orbital, label)
            })
            .collect();
        let names = self.xtb_ibo_names(&result);
        for (rank, track) in plot.diagram.ibos.iter().enumerate() {
            let orbital = PathOrbital::Localized(rank);
            let label = reshiki::path_orbitals::localized::label(track, &names);
            options.push((orbital, label));
        }
        for panel in &animation.panels {
            if !options.iter().any(|(o, _)| *o == panel.orbital) {
                options.push((
                    panel.orbital,
                    if panel.label.is_empty() {
                        self.path_animation_orbital_label(animation, panel.orbital)
                    } else {
                        panel.label.clone()
                    },
                ));
            }
        }
        (!options.is_empty()).then_some(options)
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
        let (readout, detail) = self.path_animation_readout(id);
        let transport = crate::app::widgets::Transport {
            id: "path-animation",
            label: if playing { "Pause" } else { "Play" },
            toggle: current.then(|| Action::Toggle(id).into()),
            playing,
            readout,
            detail,
            frame,
            len: animation.frames(),
            seek: Some(Box::new(move |f| Action::Seek(id, f).into())),
            step: Some(|direction| Action::Step(direction).into()),
            repeat: Some((self.appearance.playback_mode, |mode| {
                Action::Repeat(mode).into()
            })),
            speed: (self.appearance.playback_speed, |speed| {
                Action::Speed(speed).into()
            }),
            place: None,
            export: Some(
                accessible_command(
                    "path-animation-export",
                    unavailable.map_or_else(
                        || "Export the path animation".to_owned(),
                        |reason| format!("Export the path animation. {reason}"),
                    ),
                    "Export animation…",
                )
                .on_press_maybe(
                    (current && cfg!(not(target_arch = "wasm32")))
                        .then(|| Action::Export(id).into()),
                )
                .into(),
            ),
            more: None,
        };
        let turn = checkbox(animation.turn)
            .label("Turn while playing")
            .text_size(12)
            .on_toggle(move |on| Action::Edit(id, Edit::Turn(on)).into());
        let mut card = column![
            text("Reaction path").size(13),
            text(format!("{summary}\n{linked}")).size(11),
            transport.view(),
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
                let mode = if animation.is_multi_orbital() {
                    ViewMode::Multi
                } else if animation.orbital.is_some() {
                    ViewMode::Single
                } else {
                    ViewMode::Structure
                };
                let mode_control = segmented(
                    [
                        Segment::new(
                            "path-animation-mode-structure",
                            "Structure",
                            mode == ViewMode::Structure,
                            Some(Action::Edit(id, Edit::ViewMode(ViewMode::Structure)).into()),
                        )
                        .name("Show molecular structure only"),
                        Segment::new(
                            "path-animation-mode-single",
                            "Single MO",
                            mode == ViewMode::Single,
                            Some(Action::Edit(id, Edit::ViewMode(ViewMode::Single)).into()),
                        )
                        .name("Show a single molecular orbital"),
                        Segment::new(
                            "path-animation-mode-multi",
                            "Multi MO",
                            mode == ViewMode::Multi,
                            Some(Action::Edit(id, Edit::ViewMode(ViewMode::Multi)).into()),
                        )
                        .name("Show multiple molecular orbitals in synced views"),
                    ],
                    Fit::Fill,
                );
                card = card.push(field("View", mode_control));
                match mode {
                    ViewMode::Structure => {}
                    ViewMode::Single => {
                        let current = choices
                            .iter()
                            .find(|c| c.value == animation.orbital)
                            .cloned()
                            .unwrap_or_else(|| labeled(None, "Off"));
                        let orbital = select(
                            "path-animation-orbital",
                            "Orbital",
                            choices,
                            current,
                            move |choice: Labeled<Option<PathOrbital>>| {
                                Action::Edit(id, Edit::Orbital(choice.value)).into()
                            },
                        );
                        let labels = checkbox(animation.show_labels)
                            .label("Show labels")
                            .text_size(12)
                            .on_toggle(move |on| Action::Edit(id, Edit::ShowLabels(on)).into());
                        card =
                            card.push(field("Orbital", orbital)).push(labels).push(
                                text(self.path_animation_orbital_note(animation).unwrap_or(
                                    "Follows the line you click in the orbital diagram.",
                                ))
                                .size(11)
                                .style(muted_text),
                            );
                    }
                    ViewMode::Multi => {
                        let include_structure = checkbox(animation.include_structure)
                            .label("Include structure")
                            .text_size(12)
                            .on_toggle(move |on| {
                                Action::Edit(id, Edit::IncludeStructure(on)).into()
                            });
                        let labels = checkbox(animation.show_labels)
                            .label("Show labels")
                            .text_size(12)
                            .on_toggle(move |on| Action::Edit(id, Edit::ShowLabels(on)).into());
                        card = card.push(include_structure).push(labels);
                        if let Some(options) = self.path_animation_panel_options(id) {
                            let mut list = column![].spacing(4);
                            let count = animation.panels.len();
                            for (orbital, label) in options {
                                let checked = animation.panels.iter().any(|p| p.orbital == orbital);
                                let can_toggle = (!checked
                                    && count < reshiki::graphics::PathAnimation::MAX_PANELS)
                                    || (checked && count > 1);
                                let mut box_item = checkbox(checked).label(label).text_size(12);
                                if can_toggle {
                                    box_item = box_item.on_toggle(move |_| {
                                        Action::Edit(id, Edit::TogglePanel(orbital)).into()
                                    });
                                }
                                list = list.push(box_item);
                            }
                            card = card.push(list);
                        }
                        card = card.push(
                            text(
                                self.path_animation_orbital_note(animation)
                                    .unwrap_or("All views rotate and animate in sync."),
                            )
                            .size(11)
                            .style(muted_text),
                        );
                    }
                }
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
        let still = select(
            "path-animation-still",
            "Still frame",
            still_choices,
            still_current,
            move |choice: Labeled<StillFrame>| Action::Edit(id, Edit::Still(choice.value)).into(),
        );
        let styles: Vec<_> = STYLES
            .into_iter()
            .map(|style| labeled(style, crate::app::models3d::name(style)))
            .collect();
        let style_current = labeled(animation.style, crate::app::models3d::name(animation.style));
        let style = select(
            "path-animation-style",
            "Style",
            styles,
            style_current,
            move |choice: Labeled<Style>| Action::Edit(id, Edit::Style(choice.value)).into(),
        );
        let backgrounds = vec![labeled(true, "Soft card"), labeled(false, "Transparent")];
        let background_current = backgrounds
            .iter()
            .find(|b| b.value == animation.card)
            .cloned()
            .unwrap_or_else(|| labeled(true, "Soft card"));
        let background = select(
            "path-animation-background",
            "Background",
            backgrounds,
            background_current,
            move |choice: Labeled<bool>| Action::Edit(id, Edit::Card(choice.value)).into(),
        );
        card = card.push(rule::horizontal(1));
        // A still-only object has no other frame to choose.
        if !animation.still_only {
            card = card
                .push(field("Still frame", still))
                .push(text("Used for print, PDF and copy.").size(11));
        }
        card = card
            .push(field("Style", style))
            .push(field("Background", background))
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
