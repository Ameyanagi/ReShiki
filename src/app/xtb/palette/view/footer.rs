//! The palette footer with each tab's commands, the Keep full results toggle
//! and the storage details.
use super::super::{Action, Details, Shown};
use crate::app::popover::popover;
use crate::app::workspace::{accessible_command, hover_hint, muted_text};
use crate::app::xtb::results::{self, View};
use crate::app::xtb::{self, ts};
use crate::app::{App, Message};
use crate::branding::LITE;
use iced::widget::{button, checkbox, column, container, row, text, tooltip};
use iced::{Alignment, Element, Length, Theme};

const FOOTER_LINE_HEIGHT: f32 = 32.;
const CONFORMER_FOOTER_WRAP_WIDTH: f32 = 900.;

impl App {
    pub(super) fn xtb_footer<'a>(
        &'a self,
        shown: &Shown<'a>,
        view: View,
        bottom_width: Option<f32>,
    ) -> Element<'a, Message> {
        let inspector = bottom_width.is_none();
        let mut actions: Vec<Element<'a, Message>> = vec![];
        match view {
            View::Summary => {
                let labels = self.tab.xtb.palette.labels;
                actions.extend([
                    accessible_command(
                        "xtb-copy-methods",
                        "Copy methods text",
                        "Copy methods text",
                    )
                    .on_press(Action::CopyMethods.into())
                    .into(),
                    accessible_command("xtb-copy-table", "Copy the results table", "Copy table")
                        .on_press(Action::CopyTable.into())
                        .into(),
                    accessible_command(
                        "xtb-export-table",
                        "Export the results table as TSV",
                        "Export TSV…",
                    )
                    .on_press(Action::Export.into())
                    .into(),
                    toggle(
                        "xtb-labels",
                        "Show charges (on screen only)".into(),
                        labels,
                        Action::Labels(!labels),
                        inspector,
                    )
                    .into(),
                    crate::app::widgets::place_button(
                        "xtb-place-charges",
                        "Place the partial charges in the drawing as atom labels",
                        "Place partial charges",
                    )
                    .on_press_maybe(
                        (!shown.stale && !shown.stored.result.charges.is_empty())
                            .then(|| Action::PlaceCharges.into()),
                    )
                    .into(),
                ]);
            }
            View::Conformers => actions.push(xtb::conformers::footer(
                &shown.stored.result,
                self.tab.xtb.palette.ensemble.export,
            )),
            View::Path if !inspector && !ts::wh::is_scan(&shown.stored.result) => {
                actions.push(self.xtb_profile_controls(shown));
            }
            View::Log => actions.push(
                accessible_command("xtb-copy-log", "Copy the log", "Copy")
                    .on_press(Action::CopyLog.into())
                    .into(),
            ),
            View::Reaction
            | View::UvVis
            | View::Vibrations
            | View::Steps
            | View::Orbitals
            | View::Path => {}
        }
        // A tab without commands gives their row to its body.
        let actions = (!actions.is_empty()).then(|| {
            row(actions)
                .spacing(10)
                .align_y(Alignment::Center)
                .wrap()
                .vertical_spacing(4)
        });
        let (saved, extra) = self.xtb_sizes(shown);
        let keep = shown.stored.keep_full;
        let storage = match view {
            View::Vibrations if LITE => {
                "Normal modes show only if the file has them. Frequencies, intensities and thermochemistry stay in the file."
            }
            View::Vibrations => {
                "Normal modes are recomputed when shown. Frequencies, intensities and thermochemistry stay in the file."
            }
            View::Steps => {
                "Keep full results to save every step. Otherwise, the file keeps the first and last steps."
            }
            View::Orbitals => match shown.stored.result.settings {
                reshiki::qcdata::Settings::Xtb(_) if LITE => {
                    "Only orbitals saved in the file can be shown. Placed orbitals stay in the drawing."
                }
                reshiki::qcdata::Settings::Xtb(_) => {
                    "Orbitals are recomputed when shown. Placed orbitals stay in the drawing."
                }
                reshiki::qcdata::Settings::Imported { .. } => {
                    "Placed orbitals stay in the drawing. Keep full results to retain the orbital data from the imported file."
                }
            },
            View::Conformers => "Up to 32 ranked conformers stay in the file as compact frames.",
            _ => "Keep the complete calculation data in the drawing file.",
        };
        let mut storage_details = format!("{storage}\nSaved in file: {}", results::size(saved));
        if extra > 0 {
            storage_details.push_str(" · Keep full adds +");
            storage_details.push_str(&results::size(extra));
        }
        let toggle = hover_hint(
            toggle(
                "xtb-keep-full",
                "Keep full results in this file".into(),
                keep,
                Action::KeepFull(!keep),
                inspector,
            )
            .value(storage_details.clone()),
            storage_details.clone(),
            tooltip::Position::Top,
        );
        let expanded = self.tab.xtb.palette.details == Some(Details::Storage);
        let details = accessible_command("xtb-storage-details", "Storage details", "Storage…")
            .padding([2, 6])
            .expanded(expanded)
            .on_press(Action::Details((!expanded).then_some(Details::Storage)).into());
        let popup = expanded.then(|| {
            container(text(storage_details).size(12))
                .width(260)
                .padding(10)
                .style(crate::app::color_popover::surface)
                .into()
        });
        let details =
            Element::new(popover(details, popup, Action::Details(None).into()).align_end());
        let sizes = row![toggle, details].spacing(8).align_y(Alignment::Center);
        let note = shown.stored.result.omitted_bytes.map(|bytes| {
            // Imported results whose heavy data did not fit; the import lane
            // adds the source file and the reopen action here.
            footer_note(format!("Not saved in the file ({}).", results::size(bytes)))
        });
        let Some(width) = bottom_width else {
            return column![]
                .push(actions)
                .push(sizes)
                .extend(note)
                .spacing(6)
                .into();
        };
        // The wrapping Summary and Conformers commands keep one height as they wrap.
        let wraps = width < 760.
            || (shown.stored.result.task == reshiki::qcdata::Task::Conformers
                && width < CONFORMER_FOOTER_WRAP_WIDTH);
        let action_height = if wraps && view != View::Path {
            2. * FOOTER_LINE_HEIGHT + 4.
        } else {
            FOOTER_LINE_HEIGHT
        };
        column![]
            .push(actions.map(|actions| {
                container(actions)
                    .width(Length::Fill)
                    .center_y(action_height)
                    .clip(true)
            }))
            .push(
                container(sizes)
                    .width(Length::Fill)
                    .padding([2, 0])
                    .clip(true),
            )
            .extend(note.map(|note| container(note).clip(true).into()))
            .spacing(4)
            .into()
    }
}

/// A checkbox whose label can change, such as "Keep full results (+84 KB)".
fn toggle<'a>(
    id: &'static str,
    label: String,
    checked: bool,
    action: Action,
    inspector: bool,
) -> reshiki::accessibility::Button<'a, Message> {
    let message = Message::from(action);
    reshiki::accessibility::button(
        id,
        label.clone(),
        checkbox(checked)
            .label(label)
            .on_toggle({
                let message = message.clone();
                move |_| message.clone()
            })
            .size(14)
            .text_size(12)
            .text_wrapping(wrapping(inspector)),
    )
    .checked(checked)
    .on_press(message)
    .padding(0)
    .style(|theme: &Theme, _| button::Style {
        text_color: theme.palette().text,
        ..Default::default()
    })
}

fn wrapping(inspector: bool) -> text::Wrapping {
    if inspector {
        text::Wrapping::default()
    } else {
        text::Wrapping::None
    }
}

fn footer_note<'a>(note: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(note).size(11).style(muted_text).into()
}
