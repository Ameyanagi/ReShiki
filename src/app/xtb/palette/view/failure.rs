//! A failed run's card with its retry actions, the previous result, the
//! stale banner and the inline alert card.
use super::super::{Action, Shown};
use super::greyed;
use super::summary::summary;
use crate::app::workspace::accessible_command;
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, Action as XtbAction, Failed, ScfRetry, results, state, ts};
use crate::app::{App, Message};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Theme};

/// Failure details and the previous result scroll within this height.
const DETAILS_HEIGHT: f32 = 150.;

impl App {
    /// The last run's failure and the actions available for it.
    pub(super) fn xtb_failure_card(
        &self,
        failed: &Failed,
        inspector: bool,
    ) -> Element<'_, Message> {
        let retry = self.xtb_can_retry(failed);
        let (title, detail) = failed.explain(retry);
        let button = |id: &'static str, name: &'static str, label: &'static str, action| {
            reshiki::accessibility::button(id, name, text(label).size(12))
                .padding([6, 12])
                .style(crate::appearance::secondary)
                .on_press(Message::Xtb(action))
                .into()
        };
        let actions = match failed.failure.reason() {
            state::Failure::Scf(_) if retry => {
                let mut actions = vec![];
                for (retry, id, label) in [
                    (
                        ScfRetry::Iterations,
                        "xtb-retry-500",
                        "Retry with 500 SCF iterations",
                    ),
                    (ScfRetry::ForceField, "xtb-retry-gfn-ff", "Try GFN-FF"),
                ] {
                    if failed.supports_scf_retry(retry) {
                        actions.push(button(id, label, label, XtbAction::RetryScf(retry)));
                    }
                }
                if failed.scf_iteration_limit().is_some() {
                    actions.push(button(
                        "xtb-reset-retry",
                        "Reset Max SCF iterations to 250 and retry",
                        "Reset to 250 and retry",
                        XtbAction::ResetRetry,
                    ));
                }
                if failed
                    .request
                    .as_ref()
                    .is_some_and(|r| r.ts.is_none() && r.config.hotter().is_some())
                {
                    actions.push(button(
                        "xtb-retry-hot",
                        "Retry at electronic temperature 1000 K",
                        "Retry at 1000 K",
                        XtbAction::Retry,
                    ));
                }
                actions
            }
            state::Failure::Crashed { .. } => {
                let mut actions = vec![];
                if retry {
                    actions.push(button(
                        "xtb-run-again",
                        "Run the calculation again",
                        "Run again",
                        XtbAction::RunAgain,
                    ));
                }
                actions.push(button(
                    "xtb-copy-details",
                    "Copy the calculation details",
                    "Copy details",
                    XtbAction::CopyDetails,
                ));
                actions
            }
            _ => vec![],
        };
        let card = alert(false, title, detail, actions);
        if inspector {
            card
        } else {
            container(
                scrollable(card)
                    .id("xtb-failure-body")
                    .height(Length::Shrink),
            )
            .max_height(DETAILS_HEIGHT)
            .into()
        }
    }

    /// A failed run leaves the previous result available as a read-only summary.
    pub(super) fn xtb_previous_result(
        &self,
        failed: &Failed,
        inspector: bool,
    ) -> Option<Element<'_, Message>> {
        let shown = self.xtb_last_successful(failed)?;
        let expanded = self.tab.xtb.palette.previous;
        let mut label = "Last successful run".to_owned();
        if let Some(finished) = results::finished_local(&shown.stored.result) {
            label.push_str(&format!(" · {}", finished.format("%-d %b %Y %H:%M")));
        }
        let mut previous = column![
            crate::app::workspace::disclosure("xtb-results-previous", label, expanded)
                .on_press(Action::Previous.into())
        ]
        .spacing(6);
        if expanded {
            let body = column![
                text(results::headline(&shown.stored.result, shown.frame))
                    .size(12)
                    .style(greyed(true)),
                summary(
                    &shown,
                    inspector.then(|| self.inspector_width()),
                    true,
                    None
                ),
            ]
            .spacing(6);
            previous = if inspector {
                previous.push(body)
            } else {
                previous.push(container(scrollable(body)).max_height(DETAILS_HEIGHT))
            };
        }
        Some(previous.into())
    }

    /// The newest converged result for the molecule whose run failed.
    fn xtb_last_successful(&self, failed: &Failed) -> Option<Shown<'_>> {
        if failed.ts().is_some() {
            return None;
        }
        let target = failed.atoms.iter().copied().collect();
        let entry = self
            .tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .rev()
            .find(|(_, stored)| {
                matches!(stored.result.status, reshiki::qcdata::Status::Converged)
                    && !ts::is_ts(&stored.result)
                    && self.xtb_result_belongs(stored, &target)
            })?;
        self.xtb_result(entry)
    }

    pub(super) fn xtb_stale_banner(&self, shown: &Shown<'_>) -> Element<'_, Message> {
        let (message, action): (String, Element<'_, Message>) = match &self.tab.xtb.run {
            _ if ts::not_verified(&shown.stored.result) => (
                "Reaction freshness not verified. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            _ if ts::is_ts(&shown.stored.result) => (
                "The reaction changed after this search. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            Some(run) => (
                format!(
                    "Recalculating with the same settings · {}",
                    run.launch.as_ref().map_or_else(
                        || {
                            run.model_stage
                                .as_deref()
                                .unwrap_or("making the 3D model first (MMFF94s)")
                                .to_owned()
                        },
                        |_| run.progress.line_for(
                            run.config.task,
                            &run.engine_label,
                            run.seconds()
                        )
                    )
                ),
                accessible_command("xtb-results-cancel", "Cancel the calculation", "Cancel")
                    .on_press(Message::Xtb(XtbAction::Cancel))
                    .into(),
            ),
            // Builds without the engine show stored results only, and the
            // card cannot repeat every stored calculation.
            None if !xtb::can_calculate() || !shown.repeatable() => (
                "The molecule changed after this calculation. Results are kept, greyed.".into(),
                Space::new().into(),
            ),
            None => (
                "The molecule changed after this calculation. Results are kept, greyed.".into(),
                reshiki::accessibility::button(
                    "xtb-results-recalculate",
                    "Recalculate xTB, rebuilding the 3D model first",
                    text("Recalculate (rebuilds the 3D model)").size(12),
                )
                .padding([6, 12])
                .style(crate::appearance::secondary)
                .on_press(Action::Recalculate.into())
                .into(),
            ),
        };
        container(
            row![text(message).size(12).width(Length::Fill), action,]
                .spacing(12)
                .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(|theme: &Theme| {
            let warning = theme.palette().warning;
            container::Style {
                background: Some(Color { a: 0.12, ..warning }.into()),
                border: iced::Border {
                    color: warning,
                    width: 1.,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }
        })
        .into()
    }
}

/// An inline card with a round "!" icon: red for an error, amber for a
/// warning. The status bar repeats an error's sentence.
pub(in crate::app::xtb) fn alert<'a>(
    warning: bool,
    title: String,
    detail: String,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let icon = container(text("!").size(12).center())
        .width(20)
        .height(20)
        .center(20)
        .style(move |theme: &Theme| {
            let tone = if warning {
                theme.palette().warning
            } else {
                theme.palette().danger
            };
            container::Style {
                background: Some(tone.into()),
                text_color: Some(Color::WHITE),
                border: iced::Border {
                    radius: 10.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        });
    let mut words = column![text(title).size(12)].spacing(2);
    if !actions.is_empty() {
        words = words.push(row(actions).spacing(8).wrap().vertical_spacing(4));
    }
    if !detail.is_empty() {
        words = words.push(line(detail, Tone::Muted));
    }
    let content = row![icon, words.width(Length::Fill)]
        .spacing(10)
        .align_y(if warning {
            Alignment::Center
        } else {
            Alignment::Start
        });
    let card = container(content)
        .padding([8, 10])
        .width(Length::Fill)
        .style(move |theme: &Theme| {
            let tone = if warning {
                theme.palette().warning
            } else {
                theme.palette().danger
            };
            container::Style {
                background: Some(Color { a: 0.08, ..tone }.into()),
                border: iced::Border {
                    color: Color { a: 0.6, ..tone },
                    width: 1.,
                    radius: 6.0.into(),
                },
                ..Default::default()
            }
        });
    card.into()
}

#[cfg(test)]
mod tests;
