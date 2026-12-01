//! Review both reaction sides while keeping uncommon calculation settings folded.
use super::{Action, Mapping, Mode, Tone, line, send, species};
use crate::app::help::{Placement, modal};
use crate::app::workspace::accessible_command;
use crate::app::{App, Message};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

fn pin(atom: u64) -> Message {
    send(Action::Pin(atom))
}

impl App {
    pub(in crate::app) fn with_ts_review<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(dialog) = &self.tab.xtb.ts_review else {
            return base;
        };
        if !dialog.visible() {
            return base;
        }
        let current = dialog.at == self.review_stamp();
        let mut content = column![
            text(match &dialog.scheme {
                Some((index, _)) => format!("Step {} · {}", index + 1, dialog.heading()),
                None => dialog.heading().to_owned(),
            })
            .size(21),
            line(dialog.subtitle(), Tone::Muted),
        ]
        .spacing(12);
        let changes = dialog.changes.as_ref().ok();
        if let Some(pictures) = &dialog.pictures {
            let pinnable = dialog.pinnable();
            let on_pick = pinnable.then_some(pin as fn(u64) -> Message);
            let mut sides = row![].spacing(8);
            for picture in pictures {
                if let Some(drawing) = picture.preview.pin_picker(
                    &picture.marks,
                    &picture.chips,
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
            if let Some((_, reason)) = &dialog.pins.refused {
                picture = picture.push(line(reason, Tone::Error));
            } else if let Some(numbers) = &dialog.pins.confirm {
                let question =
                    reshiki::reaction_mapping::RemapError::ReplaceImportedMaps(numbers.clone())
                        .to_string();
                picture = picture.push(
                    row![
                        container(line(question, Tone::Error)).width(Length::Fill),
                        accessible_command("ts.review.replace-imported", "Replace", "Replace")
                            .on_press(send(Action::ReplaceImported)),
                        accessible_command("ts.review.keep-imported", "Cancel pin", "Cancel")
                            .on_press(send(Action::KeepImported)),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            } else if pinnable {
                picture = picture.push(line(
                    if dialog.pins.pick.is_some() {
                        "Now click its partner on the other side."
                    } else {
                        "Wrong pair? Click a reactant atom, then its product atom."
                    },
                    Tone::Muted,
                ));
            }
            if dialog.legacy && !dialog.pins.pairs.is_empty() {
                picture = picture.push(line(
                    "Older file: map numbers may be re-solved.",
                    Tone::Muted,
                ));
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
        if let Some(changes) = changes
            && !changes.hydrogens.is_empty()
        {
            content = content.push(line("Hydrogens that move", Tone::Muted));
            for entry in &changes.hydrogens {
                content = content.push(line(entry, Tone::Muted));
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
        if dialog.unmapped_isotope_hydrogen && barrier_refusal.is_none() {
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
                .on_press_maybe(dialog.scheme.is_none().then(|| send(Action::EditSpecies))),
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
                            .on_input(move |value| send(action(index, value)))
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
                accessible_command(
                    "ts.review.advanced",
                    "Advanced (path points)",
                    if dialog.advanced {
                        "▾ Advanced (path points)"
                    } else {
                        "▸ Advanced (path points)"
                    },
                )
                .checked(dialog.advanced)
                .on_press(send(Action::Advanced)),
            );
            if dialog.advanced {
                content = content.push(
                    row![
                        text("Path points (10–20)").size(12),
                        reshiki::accessibility::text_input(
                            "ts.review.path-points",
                            "Path points",
                            "15",
                            &dialog.path_points,
                        )
                        .style(crate::appearance::input_style)
                        .size(13)
                        .padding(5)
                        .width(94)
                        .on_input(|value| send(Action::PathPoints(value))),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                );
            }
        }
        if dialog.free_energy {
            content = content.push(line(
                if dialog.scheme.is_some() {
                    "Calculate the barrier free energy at 298.15 K"
                } else if dialog.mode == Mode::TransitionState {
                    "Report ΔG and ΔG‡ at 298.15 K"
                } else {
                    "Report ΔG at 298.15 K"
                },
                Tone::Muted,
            ));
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
        let valid = if current {
            let checked = species::validate(&dialog.inputs);
            if checked.is_ok() {
                content = content.push(line("Atoms and charge balance", Tone::Good));
            }
            checked.and_then(|species| dialog.can_run(&species))
        } else {
            Err("The reaction drawing changed. Close this review and try again.".into())
        };
        if let Err(error) = &valid
            && dialog.pins.confirm.is_none()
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
        let run = dialog.run_label();
        let edit = if dialog.detached_map {
            accessible_command(
                "ts.review.skip-barrier",
                "Skip barrier for this step",
                "Skip barrier for this step",
            )
            .on_press_maybe(current.then(|| send(Action::SkipBarrier)))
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
                    .then(|| send(Action::EditMap)),
            )
        };
        content = content
            .push(
                row![
                    edit,
                    Space::new().width(Length::Fill),
                    accessible_command("ts.review.cancel", "Cancel", "Cancel")
                        .on_press(send(Action::Cancel)),
                ]
                .spacing(8),
            )
            .push(
                accessible_command("ts.review.accept", run.clone(), run)
                    .width(Length::Fill)
                    .style(crate::appearance::primary)
                    .on_press_maybe(valid.is_ok().then(|| send(Action::Accept))),
            );
        modal(
            base,
            scrollable(content).into(),
            640.,
            700.,
            Placement::Fit,
            send(Action::Cancel),
        )
    }
}
