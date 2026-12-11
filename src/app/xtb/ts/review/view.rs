//! Review both reaction sides while keeping uncommon calculation settings folded.
use super::{Action, ENDPOINT_WARNING, Mapping, Mode, NO_CHANGE_NOTE, Notice, Tone, line, species};

/// Beside an enabled scan button.
const SCAN_HINT: &str = "Orbital symmetry along a rigid approach · no barrier";
use crate::app::help::{Placement, modal, no_modal};
use crate::app::widgets::dialog_actions;
use crate::app::workspace::accessible_command;
use crate::app::xtb::level::{self, Use};
use crate::app::{App, Message};
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length};
use reshiki::qcdata::{MAX_TS_IMAGES, XtbMethod};
use reshiki::reactions::review::{DEFAULT_PATH_POINTS, MIN_PATH_POINTS};

fn pin(atom: u64) -> Message {
    Action::Pin(atom).into()
}

fn pin_hydrogen(donor: Option<u64>) -> Message {
    Action::PinHydrogen(donor).into()
}

impl App {
    pub(in crate::app) fn with_ts_review<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        if let Some(warning) = &self.tab.xtb.ts_endpoint_warning {
            let content = column![
                text(warning.title).size(21),
                line(ENDPOINT_WARNING, Tone::Warning),
                dialog_actions(
                    [],
                    accessible_command("ts.review.cancel", "Cancel", "Cancel")
                        .on_press(Action::Cancel.into()),
                    accessible_command("ts.review.accept", "Continue", "Continue")
                        .style(crate::appearance::primary)
                        .on_press(Action::Accept.into()),
                ),
            ]
            .spacing(12);
            return modal(
                base,
                content.into(),
                510.,
                260.,
                Placement::Fit,
                Action::Cancel.into(),
            );
        }
        let Some(dialog) = &self.tab.xtb.ts_review else {
            return no_modal(base);
        };
        if !dialog.visible() {
            return no_modal(base);
        }
        let current = dialog.at == self.review_stamp();
        // The heading stays above the scrolling review.
        let heading = text(match &dialog.scheme {
            Some((index, _)) => format!("Step {} · {}", index + 1, dialog.heading()),
            None => dialog.heading().to_owned(),
        })
        .size(21);
        let mut content = column![].spacing(12);
        if dialog.endpoint_warning {
            content = content.push(line(ENDPOINT_WARNING, Tone::Warning));
        }
        if let Some(subtitle) = dialog.subtitle() {
            content = content.push(line(subtitle, Tone::Muted));
        }
        let changes = dialog.changes.as_ref().ok();
        if let Some(pictures) = &dialog.pictures {
            let pinnable = dialog.pinnable();
            let on_pick = pinnable.then_some((
                pin as fn(u64) -> Message,
                pin_hydrogen as fn(Option<u64>) -> Message,
            ));
            let mut sides = row![].spacing(8);
            for picture in pictures {
                if let Some(drawing) = picture.preview.pin_picker(
                    &picture.marks,
                    &picture.chips,
                    &picture.hydrogens,
                    &dialog.pins.rings,
                    on_pick,
                    230,
                ) {
                    sides = sides.push(
                        column![text(picture.label).size(13), drawing]
                            .spacing(4)
                            .width(Length::FillPortion(1)),
                    );
                }
            }
            let label = if dialog.pins.busy {
                "Matching atoms…"
            } else {
                match dialog.mapping {
                    Mapping::Proposed(_) => "Proposed changes",
                    Mapping::Finding => "Matching atoms…",
                    _ => "Drawn atom map",
                }
            };
            let mut picture = column![sides, text(label).size(13)].spacing(6);
            if let Some(changes) = changes
                && !changes.bonds.is_empty()
            {
                picture = picture.push(line(&changes.bonds, Tone::Muted));
            }
            if let Some(changes) = changes
                && !changes.hydrogens.is_empty()
            {
                let tone = if dialog.hydrogen_choice.is_some() {
                    Tone::Warning
                } else {
                    Tone::Muted
                };
                picture = picture.push(line(&changes.hydrogens, tone));
            }
            // Each route a pin could take, as buttons Tab and Enter reach:
            // the keyboard's way to the same pin as the two clicks.
            if !dialog.routes.is_empty() {
                let mut routes = row![text("Pick a route:").size(11)]
                    .spacing(4)
                    .align_y(Alignment::Center);
                for (index, (donor, acceptor, label)) in dialog.routes.iter().enumerate() {
                    routes = routes.push(
                        accessible_command(
                            format!("ts.review.route.{index}"),
                            format!("Pin H {label}"),
                            label.as_str(),
                        )
                        .on_press_maybe(
                            pinnable.then(|| Action::PinTransfer(*donor, *acceptor).into()),
                        ),
                    );
                }
                picture = picture.push(routes.wrap());
            }
            // One remove button per H pin, so a donor giving several H can
            // lose one pin and keep the others.
            if !dialog.pin_labels.is_empty() {
                let mut pinned = row![text("Pinned H:").size(11)]
                    .spacing(4)
                    .align_y(Alignment::Center);
                for (index, label) in dialog.pin_labels.iter().enumerate() {
                    pinned = pinned.push(
                        accessible_command(
                            format!("ts.review.unpin-h.{index}"),
                            format!("Unpin H {label}"),
                            format!("{label} ×"),
                        )
                        .style(iced::widget::button::text)
                        .on_press_maybe(pinnable.then(|| Action::UnpinHydrogen(index).into())),
                    );
                }
                picture = picture.push(pinned);
            }
            match dialog.pin_notice() {
                Some(Notice::Confirm(question)) => {
                    picture = picture.push(
                        row![
                            container(line(question, Tone::Error)).width(Length::Fill),
                            accessible_command("ts.review.replace-imported", "Replace", "Replace")
                                .on_press(Action::ReplaceImported.into()),
                            accessible_command("ts.review.keep-imported", "Cancel pin", "Cancel")
                                .on_press(Action::KeepImported.into()),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                Some(Notice::Refused(reason)) => picture = picture.push(line(reason, Tone::Error)),
                Some(Notice::Hint(hint)) => picture = picture.push(line(hint, Tone::Muted)),
                None => {}
            }
            if dialog.legacy {
                picture = picture.push(line("Old map numbers may change.", Tone::Muted));
            }
            content = content.push(container(picture).padding(10).width(Length::Fill).style(
                |theme: &iced::Theme| container::Style {
                    border: iced::Border {
                        color: theme.palette().primary,
                        width: 2.,
                        radius: 6.into(),
                    },
                    ..Default::default()
                },
            ));
        }
        if dialog.energy_only() {
            content = content.push(line(NO_CHANGE_NOTE, Tone::Muted));
        }
        if let Mapping::Proposed(proposal) = &dialog.mapping {
            if !proposal.complete {
                content = content.push(line(
                    "The search stopped before all atom maps were checked.",
                    Tone::Muted,
                ));
            }
            if proposal.unmatched_reactants != 0 || proposal.unmatched_products != 0 {
                content = content.push(line(
                    format!(
                        "{} reactant / {} product atoms still unmatched",
                        proposal.unmatched_reactants, proposal.unmatched_products
                    ),
                    Tone::Muted,
                ));
            }
        }
        if dialog.inferred {
            content = content.push(line(
                "Reactants and products detected from the drawing",
                Tone::Muted,
            ));
        }
        if let Some(ignored) = &dialog.ignored {
            content = content.push(line(ignored, Tone::Muted));
        }
        if let Some(note) = dialog
            .target_stereo_note
            .filter(|_| dialog.mode == Mode::TransitionState)
        {
            content = content.push(line(note, Tone::Muted));
        }
        let barrier_refusal = dialog.barrier_refusal();
        if dialog.isotope_note() && barrier_refusal.is_none() {
            content = content.push(line(
                "Isotope-labelled hydrogens need an explicit atom map.",
                Tone::Muted,
            ));
        }
        content = content.push(
            row![
                container(line(dialog.state_summary(), Tone::Muted)).width(Length::Fill),
                text("·").size(11),
                accessible_command(
                    "ts.review.state",
                    "Edit charges and unpaired electrons",
                    if dialog.edit_species { "Done" } else { "Edit" },
                )
                .checked(dialog.edit_species)
                .on_press_maybe(dialog.scheme.is_none().then(|| Action::EditSpecies.into())),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
        if dialog.edit_species && dialog.scheme.is_none() {
            for (index, input) in dialog.inputs.iter().enumerate() {
                let field =
                    |label: &'static str, value: &'a str, action: fn(usize, String) -> Action| {
                        column![
                            text(label).size(11),
                            reshiki::accessibility::text_input(
                                format!("ts.review.{index}.{label}"),
                                format!("{} · {label}", input.label),
                                "",
                                value,
                            )
                            .style(crate::appearance::input_style)
                            .size(13)
                            .padding(5)
                            .width(94)
                            .on_input(move |value| action(index, value).into())
                        ]
                        .spacing(3)
                    };
                content = content.push(
                    column![
                        text(&input.label).size(13),
                        row![
                            field("Charge", &input.charge, Action::Charge),
                            field("Unpaired electrons", &input.unpaired, Action::Unpaired),
                        ]
                        .spacing(10),
                    ]
                    .spacing(5),
                );
            }
        }
        if dialog.mode == Mode::TransitionState && dialog.retry.is_none() {
            content = content.push(
                crate::app::workspace::disclosure(
                    "ts.review.advanced",
                    "Advanced",
                    dialog.advanced,
                )
                .on_press(Action::Advanced.into()),
            );
            if dialog.advanced {
                content = content.push(
                    row![
                        text(format!("Path points ({MIN_PATH_POINTS}–{MAX_TS_IMAGES})")).size(12),
                        reshiki::accessibility::text_input(
                            "ts.review.path-points",
                            "Path points",
                            DEFAULT_PATH_POINTS,
                            &dialog.path_points,
                        )
                        .style(crate::appearance::input_style)
                        .size(13)
                        .padding(5)
                        .width(94)
                        .on_input(|value| Action::PathPoints(value).into()),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
        }
        if let Some(encounter) = dialog.encounter_line() {
            content = content.push(line(encounter, Tone::Muted));
        }
        if let Some(free_energy) = dialog.free_energy_line() {
            content = content.push(line(free_energy, Tone::Muted));
        }
        if dialog.mode == Mode::Energy {
            if let Some(reason) = barrier_refusal {
                content = content.push(line(
                    format!("Barrier not available: {reason}"),
                    Tone::Muted,
                ));
            } else if let Mapping::Failed(reason) = &dialog.mapping {
                content = content.push(line(reason, Tone::Muted));
            } else if let Err(reason) = &dialog.changes
                && !matches!(dialog.mapping, Mapping::Finding)
            {
                content = content.push(line(reason.to_string(), Tone::Muted));
            }
        }
        // A scheme step only accepts its map, and a retry keeps its search's level.
        let level = (dialog.scheme.is_none() && dialog.retry.is_none()).then(|| self.xtb_level());
        let task = if dialog.mode == Mode::Energy || dialog.energy_only() {
            Use::Energy
        } else {
            Use::Barrier
        };
        let valid = if current {
            let checked = species::validate(&dialog.inputs);
            if checked.is_ok() {
                content = content.push(line("Atoms and charge balance", Tone::Good));
            }
            checked
                .and_then(|species| dialog.can_run(&species))
                .and_then(
                    |()| match level.and_then(|level| task.refusal(level.method)) {
                        Some(reason) => Err(format!(
                            "{}: {reason}",
                            level.map_or("", |l| l.method.label())
                        )),
                        None => Ok(()),
                    },
                )
        } else {
            Err("The reaction drawing changed. Close this review and try again.".into())
        };
        if let Err(error) = &valid
            && dialog.shows_run_error(error)
        {
            content = content.push(line(
                error,
                if matches!(dialog.mapping, Mapping::Finding) || dialog.pins.busy {
                    Tone::Muted
                } else {
                    Tone::Error
                },
            ));
        }
        let run = if dialog.endpoint_warning {
            "Continue".into()
        } else {
            match level {
                Some(level) => level.button(&dialog.run_label()),
                None => dialog.run_label(),
            }
        };
        let edit = if dialog.detached_map {
            accessible_command(
                "ts.review.skip-barrier",
                "Skip barrier for this step",
                "Skip barrier for this step",
            )
            .on_press_maybe(current.then(|| Action::SkipBarrier.into()))
        } else {
            accessible_command(
                "ts.review.edit",
                "Edit map",
                if dialog.scheme.is_some() {
                    "Edit map in drawing…"
                } else {
                    "Edit map…"
                },
            )
            .style(iced::widget::button::text)
            .on_press_maybe(
                (current && !matches!(dialog.mapping, Mapping::Finding))
                    .then(|| Action::EditMap.into()),
            )
        };
        // The actions stay below the scrolling review, so Run is always
        // in view however long the review grows.
        let footer = dialog_actions(
            [edit.into()],
            accessible_command("ts.review.cancel", "Cancel", "Cancel")
                .on_press(Action::Cancel.into()),
            accessible_command("ts.review.accept", run.clone(), run)
                .style(crate::appearance::primary)
                .on_press_maybe(valid.is_ok().then(|| Action::Accept.into())),
        );
        // The second action: an orbital-symmetry scan of the same map.
        let scan = dialog.scan_ready().map(|ready| {
            let level = self.xtb_level();
            let label = match Use::Scan.refusal(level.method) {
                None => level.button("Orbitals along the path"),
                Some(_) => "Orbitals along the path".into(),
            };
            let ready = ready.and_then(|()| {
                if !current {
                    Err("The reaction drawing changed. Close this review and try again.".into())
                } else if let Some(reason) = Use::Scan.refusal(level.method) {
                    Err(format!("{}: {reason}", level.method.label()))
                } else {
                    Ok(())
                }
            });
            let button = accessible_command(
                "ts.review.scan",
                "Follow the orbitals from reactants to product (orbital symmetry)",
                label,
            )
            .style(crate::appearance::secondary)
            .on_press_maybe(ready.is_ok().then(|| Action::Scan.into()));
            let mut actions = row![button].spacing(8).align_y(Alignment::Center);
            actions = actions.push(
                container(line(
                    ready.err().unwrap_or_else(|| SCAN_HINT.into()),
                    Tone::Muted,
                ))
                .width(Length::Fill),
            );
            actions
        });
        let mut actions = column![
            heading,
            crate::app::widgets::padded_scrollable(content).height(Length::Fill),
        ]
        .spacing(12);
        // The level was chosen in Setup: named here, with its menus only
        // when it cannot run this task.
        if let Some(level) = level {
            actions = actions.push(if task.refusal(level.method).is_some() {
                level::block(
                    level,
                    task,
                    self.tab.xtb.run.is_none() && !self.tab.busy,
                    Some(self.mlip_level_summary()),
                )
            } else {
                // The card's own estimate, for the default method only.
                let estimate = if task == Use::Barrier && level.method == XtbMethod::Gfn2Xtb {
                    " · about 5–10 s for small molecules"
                } else {
                    ""
                };
                line(format!("Level: {}{estimate}", level.label()), Tone::Muted)
            });
        }
        if let Some(scan) = scan {
            actions = actions.push(scan);
        }
        modal(
            base,
            // A fixed height, at most the window's, leaves the review the
            // space the actions do not use. A sheet that fits its content
            // would let the review take that space first.
            actions.push(footer).into(),
            720.,
            700.,
            Placement::Center,
            Action::Cancel.into(),
        )
    }
}
